use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn listing_json(tests: &str) -> String {
    format!(
        "{{\"backtraceGraph\":{{\"commands\":[],\"files\":[],\"nodes\":[]}},\"kind\":\"ctestInfo\",\"tests\":[{tests}],\"version\":{{\"major\":1,\"minor\":0}}}}"
    )
}

fn one_test_json() -> String {
    listing_json(concat!(
        "{\"command\":[\"tool\",\"-E\",\"true\"],\"config\":\"Release\",",
        "\"name\":\"alpha_pass\",\"properties\":[",
        "{\"name\":\"LABELS\",\"value\":[\"smoke\",\"unit\"]},",
        "{\"name\":\"WORKING_DIRECTORY\",\"value\":\"build\"}]}"
    ))
}

#[test]
fn valid_listing_extracts_names_commands_labels_and_config() {
    let stdout = one_test_json();
    let tests = classify_listing(Some(0), stdout.as_bytes(), b"", Some("Release"))
        .expect("valid listing classifies");
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].name, "alpha_pass");
    assert_eq!(tests[0].command, vec!["tool", "-E", "true"]);
    assert_eq!(tests[0].labels, vec!["smoke", "unit"]);
    assert_eq!(tests[0].config.as_deref(), Some("Release"));
}

#[test]
fn measured_zero_listing_is_valid_and_empty() {
    let stdout = listing_json("");
    let tests = classify_listing(Some(0), stdout.as_bytes(), b"", None)
        .expect("a well-formed zero listing classifies");
    assert!(tests.is_empty());
}

#[test]
fn empty_or_failed_output_is_never_a_measured_zero() {
    for (label, exit, stdout, stderr) in [
        ("empty stdout", Some(0), "".to_string(), "".to_string()),
        (
            "whitespace stdout",
            Some(0),
            "  \n".to_string(),
            "".to_string(),
        ),
        (
            "nonzero exit with valid json",
            Some(8),
            one_test_json(),
            "".to_string(),
        ),
        ("signalled exit", None, one_test_json(), "".to_string()),
        (
            "silent success shape with stderr",
            Some(0),
            one_test_json(),
            "CMake Error at somewhere\n".to_string(),
        ),
    ] {
        assert!(
            classify_listing(exit, stdout.as_bytes(), stderr.as_bytes(), None).is_err(),
            "{label} must not classify"
        );
    }
}

#[test]
fn malformed_listing_shapes_are_rejected() {
    let cases: Vec<(&str, String)> = vec![
        ("not json", "this is not json".to_string()),
        (
            "wrong kind",
            listing_json("").replace("ctestInfo", "somethingElse"),
        ),
        (
            "wrong major",
            listing_json("").replace("\"major\":1", "\"major\":2"),
        ),
        (
            "missing tests",
            "{\"kind\":\"ctestInfo\",\"version\":{\"major\":1,\"minor\":0}}".to_string(),
        ),
        (
            "tests not an array",
            "{\"kind\":\"ctestInfo\",\"tests\":{},\"version\":{\"major\":1,\"minor\":0}}"
                .to_string(),
        ),
        (
            "entry without name",
            listing_json("{\"command\":[\"tool\"]}"),
        ),
        (
            "entry with empty name",
            listing_json("{\"command\":[\"tool\"],\"name\":\"\"}"),
        ),
        (
            "duplicate names",
            listing_json(
                "{\"command\":[\"tool\"],\"name\":\"dup\"},{\"command\":[\"tool\"],\"name\":\"dup\"}",
            ),
        ),
        (
            "command token not a string",
            listing_json("{\"command\":[\"tool\",7],\"name\":\"alpha\"}"),
        ),
        (
            "config not a string",
            listing_json("{\"command\":[\"tool\"],\"config\":3,\"name\":\"alpha\"}"),
        ),
        (
            "labels not strings",
            listing_json(
                "{\"command\":[\"tool\"],\"name\":\"alpha\",\"properties\":[{\"name\":\"LABELS\",\"value\":[1]}]}",
            ),
        ),
    ];
    for (label, stdout) in cases {
        assert!(
            classify_listing(Some(0), stdout.as_bytes(), b"", None).is_err(),
            "{label} must not classify: {stdout}"
        );
    }
}

#[test]
fn recorded_config_disagreeing_with_request_is_rejected() {
    let stdout = one_test_json();
    assert!(
        classify_listing(Some(0), stdout.as_bytes(), b"", Some("Debug")).is_err(),
        "a Release listing must not credit a Debug request"
    );
    assert!(
        classify_listing(Some(0), stdout.as_bytes(), b"", Some("Release")).is_ok(),
        "matching config classifies"
    );
    assert!(
        classify_listing(Some(0), stdout.as_bytes(), b"", None).is_ok(),
        "no requested config classifies"
    );
}

fn base_request() -> CppTestCollectionRequest {
    let root = std::env::temp_dir();
    CppTestCollectionRequest {
        stage_id: "test-stage".to_string(),
        job: "test-job".to_string(),
        step: "ctest-step".to_string(),
        unit: "core".to_string(),
        config_signature: "test-config-signature".to_string(),
        build_tree: root.join("build"),
        expected_source_root: root.join("src"),
        build_config: None,
        test_regex: None,
        label_regex: None,
    }
}

#[test]
fn request_validation_rejects_ambiguous_requests() {
    assert!(validate_request(&base_request()).is_ok());

    let mut request = base_request();
    request.build_tree = Path::new("relative/build").to_path_buf();
    let err = validate_request(&request).expect_err("relative build tree rejected");
    assert!(err.contains("not absolute"), "{err}");

    let mut request = base_request();
    request.expected_source_root = Path::new("src").to_path_buf();
    assert!(
        validate_request(&request).is_err(),
        "relative source rejected"
    );

    for mutate in [
        |r: &mut CppTestCollectionRequest| r.stage_id = "stage id".to_string(),
        |r: &mut CppTestCollectionRequest| r.job = String::new(),
        |r: &mut CppTestCollectionRequest| r.unit = "two words".to_string(),
        |r: &mut CppTestCollectionRequest| r.config_signature = "has space".to_string(),
        |r: &mut CppTestCollectionRequest| r.build_config = Some("Re lease".to_string()),
        |r: &mut CppTestCollectionRequest| r.build_config = Some("-Release".to_string()),
        |r: &mut CppTestCollectionRequest| r.test_regex = Some("-looks-like-flag".to_string()),
        |r: &mut CppTestCollectionRequest| r.label_regex = Some("two words".to_string()),
        |r: &mut CppTestCollectionRequest| r.test_regex = Some(String::new()),
    ] {
        let mut request = base_request();
        mutate(&mut request);
        assert!(
            validate_request(&request).is_err(),
            "request {request:?} must be rejected"
        );
    }

    let mut request = base_request();
    request.build_config = Some("Release".to_string());
    request.test_regex = Some("^alpha_.*$".to_string());
    request.label_regex = Some("^smoke$".to_string());
    assert!(validate_request(&request).is_ok());
    assert_eq!(
        request.requested_tokens(),
        vec![
            "stage:test-stage",
            "job:test-job",
            "step:ctest-step",
            "unit:core",
            "config:test-config-signature",
            "build-config:Release",
            "test-regex:^alpha_.*$",
            "label-regex:^smoke$",
        ]
    );
}

#[test]
fn generated_metadata_parsing_names_the_recorded_tree() {
    let text = "# CMake generated Testfile for \n# Source directory: /src/root\n# Build directory: /tree/build\nadd_test(x)\n";
    assert_eq!(
        generated_header(text, "Build directory"),
        Some("/tree/build")
    );
    assert_eq!(
        generated_header(text, "Source directory"),
        Some("/src/root")
    );
    assert_eq!(generated_header(text, "Missing"), None);

    let cache = cache_values(
        "# comment\nCMAKE_CACHEFILE_DIR:INTERNAL=/tree/build\nCMAKE_HOME_DIRECTORY:INTERNAL=/src/root\nEMPTY:BOOL=\n",
    );
    assert_eq!(
        cache.get("CMAKE_CACHEFILE_DIR").map(String::as_str),
        Some("/tree/build")
    );
    assert_eq!(
        cache.get("CMAKE_HOME_DIRECTORY").map(String::as_str),
        Some("/src/root")
    );

    let tree = Path::new("/tree/build");
    assert!(same_path_spelling("/tree/build/", tree));
    assert!(same_path_spelling("/tree/build", tree));
    assert!(!same_path_spelling("/tree/other", tree));
}

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    for _ in 0..100 {
        let ordinal = TEST_COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "aw-swe-cpp-collection-{label}-{}-{nanos}-{ordinal}",
            std::process::id()
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("could not create test dir {}: {err}", dir.display()),
        }
    }
    panic!("could not create a unique test dir for {label}");
}

fn real_home(var: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .expect("real C++ test homes must be set")
}

fn real_toolchain() -> crate::cpp_toolchain::CppToolchain {
    let pin = crate::cpp_toolchain::embedded_pin().expect("embedded pin parses");
    crate::cpp_toolchain::CppToolchain::resolve_with(
        &pin,
        Some(&real_home("LLVM_HOME")),
        Some(&real_home("CMAKE_HOME")),
        Some(&real_home("NINJA_HOME")),
        &[],
    )
    .expect("pinned toolchain resolves")
}

fn posix(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

/// Configure one real build tree with the probed CMake and
/// the pinned generator. No test binary is ever built:
/// listing must not need one.
fn configure_tree(
    toolchain: &crate::cpp_toolchain::CppToolchain,
    root: &Path,
    name: &str,
    cmake_body: &str,
    build_type: Option<&str>,
) -> (PathBuf, PathBuf) {
    let source_root = root.join(format!("{name}-src"));
    let build_tree = root.join(format!("{name}-build"));
    fs::create_dir_all(&source_root).expect("source dir");
    fs::write(
        source_root.join("CMakeLists.txt"),
        format!(
            "cmake_minimum_required(VERSION 3.20)\nproject(collection_{name} NONE)\nenable_testing()\n{cmake_body}"
        ),
    )
    .expect("cmake lists");
    let mut command = Command::new(toolchain.cmake_executable());
    command
        .arg("-S")
        .arg(&source_root)
        .arg("-B")
        .arg(&build_tree)
        .arg("-G")
        .arg(toolchain.generator())
        .arg(format!(
            "-DCMAKE_MAKE_PROGRAM={}",
            posix(toolchain.ninja_executable())
        ));
    if let Some(build_type) = build_type {
        command.arg(format!("-DCMAKE_BUILD_TYPE={build_type}"));
    }
    let output = command.output().expect("cmake configure spawns");
    assert!(
        output.status.success(),
        "configure for {name} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    (source_root, build_tree)
}

fn request_for(build_tree: &Path, source_root: &Path) -> CppTestCollectionRequest {
    CppTestCollectionRequest {
        stage_id: "test-stage".to_string(),
        job: "test-job".to_string(),
        step: "ctest-step".to_string(),
        unit: "core".to_string(),
        config_signature: "test-config-signature".to_string(),
        build_tree: build_tree.to_path_buf(),
        expected_source_root: source_root.to_path_buf(),
        build_config: None,
        test_regex: None,
        label_regex: None,
    }
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("copy dest");
    for entry in fs::read_dir(from).expect("copy source") {
        let entry = entry.expect("copy entry");
        let dest = to.join(entry.file_name());
        let kind = entry.file_type().expect("copy kind");
        if kind.is_dir() {
            copy_tree(&entry.path(), &dest);
        } else {
            fs::copy(entry.path(), dest).expect("copy file");
        }
    }
}

fn two_test_body(root: &Path) -> String {
    let marker = root.join("body-ran.marker");
    format!(
        concat!(
            "add_test(NAME alpha_pass COMMAND \"${{CMAKE_COMMAND}}\" -E true)\n",
            "add_test(NAME beta_fail_if_run COMMAND \"${{CMAKE_COMMAND}}\" -E false)\n",
            "add_test(NAME body_control COMMAND \"${{CMAKE_COMMAND}}\" -E touch \"{marker}\")\n",
            "set_tests_properties(beta_fail_if_run PROPERTIES LABELS \"smoke;unit\")\n"
        ),
        marker = posix(&marker)
    )
}

#[test]
fn real_listing_names_tests_without_running_any_body() {
    let toolchain = real_toolchain();
    let root = unique_temp_dir("real-body");
    let (source_root, build_tree) =
        configure_tree(&toolchain, &root, "full", &two_test_body(&root), None);

    let zero = collect_tests(
        &toolchain,
        &request_for(&build_tree, &source_root),
        Duration::ZERO,
    );
    assert_eq!(zero.status, CppTestCollectionStatus::Incomplete, "{zero:?}");
    assert_eq!(zero.total_tests(), None, "{zero:?}");

    let run = collect_tests(
        &toolchain,
        &request_for(&build_tree, &source_root),
        Duration::from_secs(60),
    );
    assert_eq!(run.status, CppTestCollectionStatus::Complete, "{run:?}");
    assert_eq!(run.total_tests(), Some(3), "{run:?}");
    let names: Vec<&str> = run.tests.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["alpha_pass", "beta_fail_if_run", "body_control"]
    );
    let beta = &run.tests[1];
    assert_eq!(beta.labels, vec!["smoke", "unit"]);
    assert!(beta.command.ends_with(&["false".to_string()]), "{beta:?}");
    assert_eq!(
        run.completed_scopes,
        vec![CppCompletedScope {
            unit: "core".to_string(),
            config_signature: "test-config-signature".to_string(),
        }]
    );
    // The control fails this test if any body ran: beta would
    // fail the run and body_control would write its marker.
    let marker = root.join("body-ran.marker");
    assert!(
        !marker.exists(),
        "a test body ran during listing: {}",
        marker.display()
    );
}

#[test]
fn real_zero_is_complete_for_the_empty_tree_even_though_another_has_tests() {
    let toolchain = real_toolchain();
    let root = unique_temp_dir("real-zero");
    let (full_source, full_tree) =
        configure_tree(&toolchain, &root, "full", &two_test_body(&root), None);
    let (empty_source, empty_tree) = configure_tree(&toolchain, &root, "empty", "", None);

    let full = collect_tests(
        &toolchain,
        &request_for(&full_tree, &full_source),
        Duration::from_secs(60),
    );
    assert_eq!(full.total_tests(), Some(3), "{full:?}");

    let empty = collect_tests(
        &toolchain,
        &request_for(&empty_tree, &empty_source),
        Duration::from_secs(60),
    );
    assert_eq!(empty.status, CppTestCollectionStatus::Complete, "{empty:?}");
    assert_eq!(empty.total_tests(), Some(0), "{empty:?}");
    assert_eq!(empty.completed_scopes.len(), 1, "{empty:?}");
    assert!(empty.reason.is_none(), "{empty:?}");

    // A selection matching nothing in the full tree is also a
    // measured zero for that selection, not a failure.
    let mut request = request_for(&full_tree, &full_source);
    request.test_regex = Some("^nomatch_.*$".to_string());
    let none_matched = collect_tests(&toolchain, &request, Duration::from_secs(60));
    assert_eq!(none_matched.total_tests(), Some(0), "{none_matched:?}");
}

#[test]
fn real_selection_and_configuration_narrow_the_listing() {
    let toolchain = real_toolchain();
    let root = unique_temp_dir("real-selection");
    let (source_root, build_tree) =
        configure_tree(&toolchain, &root, "full", &two_test_body(&root), None);

    let mut request = request_for(&build_tree, &source_root);
    request.test_regex = Some("^alpha_pass$".to_string());
    let run = collect_tests(&toolchain, &request, Duration::from_secs(60));
    assert_eq!(run.total_tests(), Some(1), "{run:?}");
    assert_eq!(run.tests[0].name, "alpha_pass");

    let mut request = request_for(&build_tree, &source_root);
    request.label_regex = Some("^smoke$".to_string());
    let run = collect_tests(&toolchain, &request, Duration::from_secs(60));
    assert_eq!(run.total_tests(), Some(1), "{run:?}");
    assert_eq!(run.tests[0].name, "beta_fail_if_run");

    let mut request = request_for(&build_tree, &source_root);
    request.build_config = Some("Release".to_string());
    let run = collect_tests(&toolchain, &request, Duration::from_secs(60));
    assert_eq!(run.total_tests(), Some(3), "{run:?}");
    assert!(
        run.tests
            .iter()
            .all(|test| test.config.as_deref() == Some("Release")),
        "every listed test records the requested configuration: {run:?}"
    );
}

#[test]
fn real_tests_in_a_subdirectory_are_listed_from_the_top_tree() {
    let toolchain = real_toolchain();
    let root = unique_temp_dir("real-subdir");
    let subdir_source = root.join("full-src").join("tests");
    fs::create_dir_all(&subdir_source).expect("subdir source");
    fs::write(
        subdir_source.join("CMakeLists.txt"),
        "add_test(NAME nested_case COMMAND \"${CMAKE_COMMAND}\" -E true)\n",
    )
    .expect("subdir cmake lists");
    let (source_root, build_tree) =
        configure_tree(&toolchain, &root, "full", "add_subdirectory(tests)\n", None);

    let run = collect_tests(
        &toolchain,
        &request_for(&build_tree, &source_root),
        Duration::from_secs(60),
    );
    assert_eq!(run.status, CppTestCollectionStatus::Complete, "{run:?}");
    assert_eq!(run.total_tests(), Some(1), "{run:?}");
    assert_eq!(run.tests[0].name, "nested_case");
}

#[test]
fn real_unconfigured_tree_is_incomplete_never_a_zero() {
    let toolchain = real_toolchain();
    let root = unique_temp_dir("real-bare");
    let bare = root.join("bare-build");
    let (source_root, _wanted) = configure_tree(&toolchain, &root, "wanted", "", None);
    fs::create_dir_all(&bare).expect("bare tree");

    let run = collect_tests(
        &toolchain,
        &request_for(&bare, &source_root),
        Duration::from_secs(60),
    );
    assert_eq!(run.status, CppTestCollectionStatus::Incomplete, "{run:?}");
    assert_eq!(run.total_tests(), None, "{run:?}");
    assert!(run.completed_scopes.is_empty(), "{run:?}");
    assert!(
        run.reason
            .as_deref()
            .expect("reason")
            .contains("CTestTestfile"),
        "{run:?}"
    );
}

#[test]
fn real_copied_or_mispointed_tree_is_stale_never_credited() {
    let toolchain = real_toolchain();
    let root = unique_temp_dir("real-stale");
    let (source_root, build_tree) =
        configure_tree(&toolchain, &root, "full", &two_test_body(&root), None);
    let copied = root.join("copied-build");
    copy_tree(&build_tree, &copied);

    let stale = collect_tests(
        &toolchain,
        &request_for(&copied, &source_root),
        Duration::from_secs(60),
    );
    assert_eq!(
        stale.status,
        CppTestCollectionStatus::Incomplete,
        "{stale:?}"
    );
    assert_eq!(stale.total_tests(), None, "{stale:?}");
    assert!(
        stale.reason.as_deref().expect("reason").contains("stale"),
        "{stale:?}"
    );

    let wrong_source = root.join("other-src");
    fs::create_dir_all(&wrong_source).expect("wrong source");
    let mispointed = collect_tests(
        &toolchain,
        &request_for(&build_tree, &wrong_source),
        Duration::from_secs(60),
    );
    assert_eq!(
        mispointed.status,
        CppTestCollectionStatus::Incomplete,
        "{mispointed:?}"
    );
    assert_eq!(mispointed.total_tests(), None, "{mispointed:?}");
}

#[test]
fn real_corrupt_testfile_is_incomplete_never_a_zero() {
    let toolchain = real_toolchain();
    let root = unique_temp_dir("real-corrupt");
    let (source_root, build_tree) =
        configure_tree(&toolchain, &root, "full", &two_test_body(&root), None);
    let testfile = build_tree.join("CTestTestfile.cmake");
    let mut text = fs::read_to_string(&testfile).expect("testfile reads");
    text.push_str("this is ((( not cmake at all\n");
    fs::write(&testfile, text).expect("corrupt testfile written");

    let run = collect_tests(
        &toolchain,
        &request_for(&build_tree, &source_root),
        Duration::from_secs(60),
    );
    assert_eq!(run.status, CppTestCollectionStatus::Incomplete, "{run:?}");
    assert_eq!(run.total_tests(), None, "{run:?}");
    assert!(run.completed_scopes.is_empty(), "{run:?}");
    assert_eq!(run.native_exit, Some(8), "{run:?}");
}

#[test]
fn real_wrong_build_configuration_is_incomplete() {
    let toolchain = real_toolchain();
    let root = unique_temp_dir("real-config");
    let (source_root, build_tree) = configure_tree(
        &toolchain,
        &root,
        "full",
        &two_test_body(&root),
        Some("Release"),
    );

    let mut request = request_for(&build_tree, &source_root);
    request.build_config = Some("Debug".to_string());
    let wrong = collect_tests(&toolchain, &request, Duration::from_secs(60));
    assert_eq!(
        wrong.status,
        CppTestCollectionStatus::Incomplete,
        "{wrong:?}"
    );
    assert_eq!(wrong.total_tests(), None, "{wrong:?}");
    assert!(
        wrong
            .reason
            .as_deref()
            .expect("reason")
            .contains("build configuration"),
        "{wrong:?}"
    );

    let mut request = request_for(&build_tree, &source_root);
    request.build_config = Some("Release".to_string());
    let right = collect_tests(&toolchain, &request, Duration::from_secs(60));
    assert_eq!(right.total_tests(), Some(3), "{right:?}");
}

#[test]
fn real_hanging_listing_times_out_as_incomplete_never_zero() {
    let toolchain = real_toolchain();
    let root = unique_temp_dir("real-hang");
    let source_root = root.join("hang-src");
    let build_tree = root.join("hang-build");
    fs::create_dir_all(&source_root).expect("source dir");
    fs::create_dir_all(&build_tree).expect("build dir");
    // A test file whose loading loops at parse time: ctest
    // itself never gets to listing, so only the deadline
    // observes it.
    fs::write(
        build_tree.join("CTestTestfile.cmake"),
        format!(
            "# CMake generated Testfile for \n# Source directory: {}\n# Build directory: {}\nexecute_process(COMMAND \"{}\" -E sleep 30)\nadd_test([=[slow]=] \"{}\" \"-E\" \"true\")\n",
            posix(&source_root),
            posix(&build_tree),
            posix(toolchain.cmake_executable()),
            posix(toolchain.cmake_executable()),
        ),
    )
    .expect("hanging testfile");
    fs::write(
        build_tree.join("CMakeCache.txt"),
        format!(
            "CMAKE_CACHEFILE_DIR:INTERNAL={}\nCMAKE_HOME_DIRECTORY:INTERNAL={}\n",
            posix(&build_tree),
            posix(&source_root),
        ),
    )
    .expect("hanging cache");

    let started = std::time::Instant::now();
    let run = collect_tests(
        &toolchain,
        &request_for(&build_tree, &source_root),
        Duration::from_secs(2),
    );
    let elapsed = started.elapsed();
    assert_eq!(run.status, CppTestCollectionStatus::Incomplete, "{run:?}");
    assert_eq!(run.total_tests(), None, "{run:?}");
    assert!(run.completed_scopes.is_empty(), "{run:?}");
    assert!(
        run.reason.as_deref().expect("reason").contains("timed out"),
        "{run:?}"
    );
    assert!(
        elapsed < Duration::from_secs(15),
        "timeout kill took {elapsed:?}"
    );
}
