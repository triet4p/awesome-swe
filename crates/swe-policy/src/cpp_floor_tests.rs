use super::{
    CppFloor, MappingIssue, MappingVerdict, PIN_LOCK_PATH, evaluate_mapping, is_protected_path,
    parse_policy,
};

const POLICY: &str = "\
[cpp_floor]
project = \"native\"
recipe = \"native/CMakeLists.txt\"
pin_lock = \"tools/cpp-floor.lock\"
style_file = \"native/.clang-format\"
tidy_config = \"native/.clang-tidy\"
workflow = \".github/workflows/cpp-stage.yml\"
job = \"test\"
step = \"ctest\"

[[cpp_floor.unit]]
id = \"core\"
directories = [\"native/core\", \"native/shared\"]

[[cpp_floor.unit]]
id = \"app\"
directories = [\"native/app\", \"native/shared\"]

[cpp_floor.stage]
id = \"unit\"
";

const WORKFLOW_MATCH: &str = "\
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - id: ctest
        run: ctest --test-dir build
";

fn floor() -> CppFloor {
    parse_policy(POLICY).expect("parses").expect("enabled")
}

#[test]
fn parses_the_declared_floor_shape() {
    let parsed = floor();
    assert_eq!(parsed.project, "native");
    assert_eq!(parsed.recipe, "native/CMakeLists.txt");
    assert_eq!(parsed.pin_lock, PIN_LOCK_PATH);
    assert_eq!(parsed.style_file, "native/.clang-format");
    assert_eq!(parsed.tidy_config, "native/.clang-tidy");
    assert_eq!(parsed.workflow, ".github/workflows/cpp-stage.yml");
    assert_eq!(parsed.job, "test");
    assert_eq!(parsed.step, "ctest");
    assert_eq!(parsed.units.len(), 2);
    assert_eq!(parsed.units[0].id, "core");
    assert_eq!(
        parsed.units[0].directories,
        ["native/core", "native/shared"]
    );
    assert_eq!(parsed.units[1].directories, ["native/app", "native/shared"]);
    assert_eq!(parsed.stage.id, "unit");
    // Shared directories across units are declared ownership,
    // not a duplicate: both units legitimately consume them.
    assert!(parsed.validate().is_ok());
}

#[test]
fn absent_subsection_disables_without_error() {
    assert_eq!(parse_policy("").expect("absent"), None);
    assert!(
        parse_policy("[edge_policy.cargo]\nallow = []\n")
            .expect("other sections only")
            .is_none()
    );
    // An unrelated floor subsection alone does not enable this one.
    let other = POLICY.replace("cpp_floor", "java_floor");
    assert!(parse_policy(&other).expect("absent").is_none());
}

#[test]
fn present_but_invalid_is_an_error_not_absence() {
    // Missing a required field: present, so it must not read
    // as disabled.
    let missing = POLICY.replace("step = \"ctest\"\n", "");
    assert!(parse_policy(&missing).is_err());
    // Unknown key inside the subsection.
    let unknown = POLICY.replace(
        "step = \"ctest\"\n",
        "step = \"ctest\"\nextra_key = \"x\"\n",
    );
    assert!(parse_policy(&unknown).is_err());
    // Duplicate TOML key inside the subsection.
    let dup_key = POLICY.replace("step = \"ctest\"\n", "step = \"ctest\"\nstep = \"ctest\"\n");
    assert!(parse_policy(&dup_key).is_err());
    // Malformed TOML where the subsection starts.
    assert!(parse_policy("[cpp_floor\n").is_err());
}

#[test]
fn bad_references_are_rejected() {
    let cases: Vec<String> = vec![
        // A competing pin lock is never an alternate pin.
        POLICY.replace("tools/cpp-floor.lock", "tools/other.lock"),
        POLICY.replace("tools/cpp-floor.lock", "tools/cpp-floor.lock.bak"),
        // Workflow outside the workflows tree, or not YAML.
        POLICY.replace(
            ".github/workflows/cpp-stage.yml",
            ".github/other/cpp-stage.yml",
        ),
        POLICY.replace(".github/workflows/cpp-stage.yml", "ci/cpp-stage.yml"),
        POLICY.replace(
            ".github/workflows/cpp-stage.yml",
            ".github/workflows/cpp-stage.txt",
        ),
        // Recipe outside the declared project boundary.
        POLICY.replace("native/CMakeLists.txt", "other/CMakeLists.txt"),
        POLICY.replace("native/CMakeLists.txt", "native2/CMakeLists.txt"),
        POLICY.replace("native/CMakeLists.txt", "native"),
        // Glob, traversal, absolute, and selector spellings.
        POLICY.replace("native/CMakeLists.txt", "native/*/CMakeLists.txt"),
        POLICY.replace("native/.clang-format", "../.clang-format"),
        POLICY.replace("native/.clang-format", "/abs/.clang-format"),
        POLICY.replace("native/.clang-tidy", ":native/.clang-tidy"),
        POLICY.replace("native/.clang-tidy", "native/../.clang-tidy"),
        // Unit directory outside the project boundary.
        POLICY.replace("native/core", "elsewhere/core"),
        // "" is the snapshot root, outside a non-root project.
        POLICY.replace(
            "directories = [\"native/core\", \"native/shared\"]",
            "directories = [\"\"]",
        ),
        POLICY.replace("native/core", "native2/core"),
    ];
    for case in &cases {
        assert!(parse_policy(case).is_err(), "must reject:\n{case}");
    }
}

#[test]
fn bad_scope_shape_is_rejected() {
    // No units at all.
    let no_units = POLICY.replace(
        "[[cpp_floor.unit]]\nid = \"core\"\ndirectories = [\"native/core\", \"native/shared\"]\n\n[[cpp_floor.unit]]\nid = \"app\"\ndirectories = [\"native/app\", \"native/shared\"]\n\n",
        "",
    );
    assert!(parse_policy(&no_units).is_err(), "no units:\n{no_units}");
    // Unit with no directories.
    let empty_dirs = POLICY.replace(
        "directories = [\"native/core\", \"native/shared\"]",
        "directories = []",
    );
    assert!(parse_policy(&empty_dirs).is_err());
    // Duplicate directory inside one unit.
    let dup_dir = POLICY.replace(
        "directories = [\"native/core\", \"native/shared\"]",
        "directories = [\"native/core\", \"native/core\"]",
    );
    assert!(parse_policy(&dup_dir).is_err());
    // Duplicate unit id.
    let dup_id = POLICY.replace("id = \"app\"", "id = \"core\"");
    assert!(parse_policy(&dup_id).is_err());
    // Unit ids and mapping ids cannot smuggle whitespace.
    let spaced_unit = POLICY.replace("id = \"core\"", "id = \"co re\"");
    assert!(parse_policy(&spaced_unit).is_err());
    let spaced_job = POLICY.replace("job = \"test\"", "job = \"te st\"");
    assert!(parse_policy(&spaced_job).is_err());
    // Bad project spelling.
    let bad_project = POLICY.replace("project = \"native\"", "project = \"../native\"");
    assert!(parse_policy(&bad_project).is_err());
}

#[test]
fn root_project_accepts_root_recipe_and_unit() {
    let root = POLICY
        .replace("project = \"native\"", "project = \"\"")
        .replace("native/CMakeLists.txt", "CMakeLists.txt")
        .replace("\"native/core\", \"native/shared\"", "\"\"")
        .replace(
            "\"native/app\", \"native/shared\"",
            "\"src/app\", \"shared\"",
        );
    let parsed = parse_policy(&root).expect("parses").expect("enabled");
    assert_eq!(parsed.project, "");
    assert_eq!(parsed.recipe, "CMakeLists.txt");
    assert_eq!(parsed.units[0].directories, [""]);
}

#[test]
fn pin_lock_path_is_protected() {
    assert!(is_protected_path(PIN_LOCK_PATH));
    assert!(!is_protected_path("tools/cpp-floor.lock.bak"));
}

#[test]
fn reference_paths_name_every_trusted_reference() {
    let parsed = floor();
    assert_eq!(
        parsed.reference_paths(),
        [
            "tools/cpp-floor.lock",
            "native/CMakeLists.txt",
            "native/.clang-format",
            "native/.clang-tidy",
            ".github/workflows/cpp-stage.yml",
        ]
    );
}

#[test]
fn mapping_matches_only_the_declared_job_and_step() {
    let outcome = evaluate_mapping(&floor(), Some(WORKFLOW_MATCH));
    assert_eq!(outcome.verdict, MappingVerdict::Matched);
    assert_eq!(outcome.issue, None);
}

#[test]
fn mapping_absent_is_a_violation_and_unreadable_is_incomplete() {
    let floor = floor();
    let missing = evaluate_mapping(&floor, None);
    assert_eq!(missing.verdict, MappingVerdict::Violation);
    assert_eq!(missing.issue, Some(MappingIssue::MissingWorkflow));

    let no_job = evaluate_mapping(&floor, Some("jobs:\n  build:\n    steps: []\n"));
    assert_eq!(no_job.verdict, MappingVerdict::Violation);
    assert_eq!(no_job.issue, Some(MappingIssue::MissingJob));

    let no_step = WORKFLOW_MATCH.replace("id: ctest", "id: other");
    let outcome = evaluate_mapping(&floor, Some(&no_step));
    assert_eq!(outcome.verdict, MappingVerdict::Violation);
    assert_eq!(outcome.issue, Some(MappingIssue::MissingStep));

    let no_run = WORKFLOW_MATCH.replace("        run: ctest --test-dir build\n", "");
    let outcome = evaluate_mapping(&floor, Some(&no_run));
    assert_eq!(outcome.verdict, MappingVerdict::Violation);
    assert_eq!(outcome.issue, Some(MappingIssue::MissingRun));

    let garbled = evaluate_mapping(&floor, Some("jobs: [unclosed\n"));
    assert_eq!(garbled.verdict, MappingVerdict::Incomplete);
}

#[test]
fn mapping_matrix_reusable_and_duplicate_steps_do_not_match() {
    let floor = floor();
    let matrix = WORKFLOW_MATCH.replace(
        "    runs-on: ubuntu-latest\n",
        "    strategy:\n      matrix:\n        cfg: [Release]\n    runs-on: ubuntu-latest\n",
    );
    let outcome = evaluate_mapping(&floor, Some(&matrix));
    assert_eq!(outcome.verdict, MappingVerdict::Violation);
    assert_eq!(outcome.issue, Some(MappingIssue::MissingRun));

    let reusable = "jobs:\n  test:\n    uses: ./.github/workflows/shared.yml\n";
    let outcome = evaluate_mapping(&floor, Some(reusable));
    assert_eq!(outcome.verdict, MappingVerdict::Violation);
    assert_eq!(outcome.issue, Some(MappingIssue::MissingStep));

    let dup_step = WORKFLOW_MATCH.replace(
        "        run: ctest --test-dir build\n",
        "        run: ctest --test-dir build\n      - id: ctest\n        run: ctest other\n",
    );
    let outcome = evaluate_mapping(&floor, Some(&dup_step));
    assert_eq!(outcome.verdict, MappingVerdict::Incomplete);
}

#[test]
fn hand_assembled_invalid_floor_cannot_match() {
    let mut bad = floor();
    bad.pin_lock = "tools/other.lock".into();
    assert_eq!(
        evaluate_mapping(&bad, Some(WORKFLOW_MATCH)).verdict,
        MappingVerdict::Incomplete
    );
    let mut bad = floor();
    bad.units[0].directories.push("elsewhere/x".into());
    assert_eq!(
        evaluate_mapping(&bad, Some(WORKFLOW_MATCH)).verdict,
        MappingVerdict::Incomplete
    );
}
