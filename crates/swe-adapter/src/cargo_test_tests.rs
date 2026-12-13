use super::*;
use crate::rust_toolchain::parse_toolchain_pin;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn verified_toolchain() -> RustToolchain {
    let pin =
        parse_toolchain_pin(include_str!("../../../rust-toolchain.toml")).expect("repo pin parses");
    RustToolchain::resolve(&pin).expect("pinned toolchain resolves")
}

fn request(required_targets: &[&str]) -> CargoTestRequest {
    CargoTestRequest {
        stage_id: "unit".to_string(),
        job: "test".to_string(),
        step: "cargo-test".to_string(),
        scope: RustMetadataScope::default(),
        required_targets: required_targets.iter().map(|t| t.to_string()).collect(),
    }
}

fn evaluate(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    req: &CargoTestRequest,
) -> CargoTestRun {
    let prepared = prepare_request(req).expect("request prepares");
    evaluate_cargo_test_output(
        exit_code,
        stdout,
        stderr,
        Path::new("snapshot"),
        req,
        &prepared,
        Some("1.100.0".to_string()),
    )
}

fn payload() -> (Vec<u8>, Vec<u8>) {
    // The lib target ran twice with the same two tests.
    let stdout = b"tests::t_one: test\ntests::t_two: test\n2 tests, 0 benchmarks\n\ntests::t_one: test\ntests::t_two: test\n2 tests, 0 benchmarks\n\nit_one: test\n1 test, 0 benchmarks\n".to_vec();
    let stderr = b"   Compiling probe v0.1.0\n     Running unittests src\\lib.rs (target\\debug\\probe.exe)\n     Running unittests src\\lib.rs (target\\debug\\probe.exe)\n     Running tests\\it.rs (target\\debug\\it.exe)\n".to_vec();
    (stdout, stderr)
}

#[test]
fn multi_target_aggregation_dedups_and_requires_targets() {
    let req = request(&["src/lib.rs", "tests/it.rs"]);
    let (stdout, stderr) = payload();
    let run = evaluate(Some(0), &stdout, &stderr, &req);
    assert_eq!(run.status, RustNativeRunStatus::Completed, "{run:?}");
    // The lib target ran twice with the same two tests: counted once.
    assert_eq!(run.total_tests, Some(3), "{run:?}");
    assert_eq!(run.targets[0].source, "src/lib.rs");
    assert_eq!(run.targets[0].tests, ["tests::t_one", "tests::t_two"]);
    assert_eq!(run.targets[1].source, "tests/it.rs");
    assert_eq!(run.targets[1].tests, ["it_one"]);
    // The declared stage binding is echoed unchanged.
    let binding = (run.stage_id.as_str(), run.job.as_str(), run.step.as_str());
    assert_eq!(binding, ("unit", "test", "cargo-test"), "{run:?}");
    assert_eq!(
        run.requested[..3],
        ["stage:unit", "job:test", "step:cargo-test"]
    );

    // A required target absent from the payload fails the run
    // instead of being silently dropped from the count.
    let req = request(&["src/lib.rs", "tests/missing.rs"]);
    let run = evaluate(Some(0), &stdout, &stderr, &req);
    assert_eq!(run.status, RustNativeRunStatus::Failed, "{run:?}");
    assert_eq!(run.total_tests, None, "{run:?}");
    assert!(run.targets.is_empty(), "{run:?}");
    assert!(
        run.reason
            .as_deref()
            .is_some_and(|reason| reason.contains("tests/missing.rs")),
        "{run:?}"
    );
}

#[test]
fn counted_zero_completes_but_disagreement_never_does() {
    let req = request(&["src/lib.rs"]);
    let stderr = b"     Running unittests src/lib.rs (target/debug/probe.exe)\n";
    let run = evaluate(Some(0), b"0 tests, 0 benchmarks\n", stderr, &req);
    assert_eq!(run.status, RustNativeRunStatus::Completed, "{run:?}");
    assert_eq!(run.total_tests, Some(0), "{run:?}");

    // Exit/payload disagreement: a parseable payload under a
    // failing exit is still a failure with no count claimed.
    let run = evaluate(Some(101), b"0 tests, 0 benchmarks\n", stderr, &req);
    assert_eq!(run.status, RustNativeRunStatus::Failed, "{run:?}");
    assert_eq!(run.total_tests, None, "{run:?}");

    // Summary/list disagreement, garbage lines, missing
    // sections, and an empty payload all fail, never zero.
    for stdout in [
        &b"tests::t_one: test\n2 tests, 0 benchmarks\n"[..],
        b"not a list line\n",
        b"tests::t_one: test\n",
        b"",
    ] {
        let run = evaluate(Some(0), stdout, stderr, &req);
        assert_eq!(run.status, RustNativeRunStatus::Failed, "{run:?}");
        assert_eq!(run.total_tests, None, "{run:?}");
    }
    let two_headers = b"     Running unittests src/lib.rs (target/debug/a.exe)\n     Running tests/it.rs (target/debug/b.exe)\n";
    let run = evaluate(Some(0), b"0 tests, 0 benchmarks\n", two_headers, &req);
    assert_eq!(run.status, RustNativeRunStatus::Failed, "{run:?}");
    assert_eq!(run.total_tests, None, "{run:?}");
}

#[test]
fn invalid_stage_binding_and_targets_fail_before_spawn() {
    let toolchain = verified_toolchain();
    let root = unique_temp_dir("invalid");
    let mut bad_stage = request(&["src/lib.rs"]);
    bad_stage.stage_id = "my stage".to_string();
    let cases = [
        (bad_stage, Duration::from_secs(10), "stage id"),
        (
            request(&["../outside.rs"]),
            Duration::from_secs(10),
            "../outside.rs",
        ),
        (request(&["src/lib.rs"]), Duration::ZERO, "timeout"),
    ];
    for (req, timeout, needle) in cases {
        let run = run_cargo_test_collection(&toolchain, &root, &req, timeout);
        assert_eq!(run.status, RustNativeRunStatus::Failed, "{run:?}");
        assert_eq!(run.total_tests, None, "{run:?}");
        assert!(
            run.reason.as_deref().is_some_and(|r| r.contains(needle)),
            "{run:?}"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn zero_tests_count_as_zero_on_a_real_crate() {
    let toolchain = verified_toolchain();
    let root = unique_temp_dir("zero");
    write_fixture(&root, "pub fn f() {}\n");
    let req = request(&["src/lib.rs"]);
    let run = run_cargo_test_collection(&toolchain, &root, &req, Duration::from_secs(120));
    assert_eq!(run.status, RustNativeRunStatus::Completed, "{run:?}");
    assert_eq!(run.total_tests, Some(0), "{run:?}");
    assert_eq!(run.targets[0].source, "src/lib.rs");
    assert!(run.targets[0].tests.is_empty(), "{run:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn neighbouring_targets_count_under_one_stage() {
    let toolchain = verified_toolchain();
    let root = unique_temp_dir("multi");
    write_fixture(
        &root,
        "pub fn f() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t_one() {}\n}\n",
    );
    fs::create_dir_all(root.join("tests")).expect("tests dir");
    fs::write(
            root.join("tests/it.rs"),
            "#[test]\nfn it_one() {}\n\n#[test]\nfn it_two() { panic!(\"list mode never runs bodies\"); }\n",
        )
        .expect("write integration test");
    let req = request(&["src/lib.rs", "tests/it.rs"]);
    let run = run_cargo_test_collection(&toolchain, &root, &req, Duration::from_secs(120));
    assert_eq!(run.status, RustNativeRunStatus::Completed, "{run:?}");
    assert_eq!(run.total_tests, Some(3), "{run:?}");
    assert_eq!(run.targets[0].tests, ["tests::t_one"], "{run:?}");
    assert_eq!(run.targets[1].tests, ["it_one", "it_two"], "{run:?}");
    assert_eq!(run.version.as_deref(), Some(toolchain.version()), "{run:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn compile_failure_is_never_a_counted_zero() {
    let toolchain = verified_toolchain();
    let root = unique_temp_dir("broken");
    write_fixture(&root, "pub fn f( {}\n");
    let req = request(&["src/lib.rs"]);
    let run = run_cargo_test_collection(&toolchain, &root, &req, Duration::from_secs(120));
    assert_eq!(run.status, RustNativeRunStatus::Failed, "{run:?}");
    assert_eq!(run.total_tests, None, "{run:?}");
    assert_eq!(run.native_exit, Some(101), "{run:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn timeout_kills_the_run_and_claims_no_count() {
    let toolchain = verified_toolchain();
    let root = unique_temp_dir("hang");
    write_fixture(&root, "pub fn f() {}\n");
    fs::write(
        root.join("build.rs"),
        "fn main() { std::thread::sleep(std::time::Duration::from_secs(30)); }\n",
    )
    .expect("write build script");
    let req = request(&["src/lib.rs"]);
    let run = run_cargo_test_collection(&toolchain, &root, &req, Duration::from_millis(300));
    assert_eq!(run.status, RustNativeRunStatus::Failed, "{run:?}");
    assert_eq!(run.total_tests, None, "{run:?}");
    assert_eq!(run.native_exit, None, "{run:?}");
    let reason = run.reason.as_deref().unwrap_or_default();
    assert!(reason.contains("timed out"), "{run:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn multi_package_workspace_fails_before_collection() {
    let toolchain = verified_toolchain();
    let root = unique_temp_dir("workspace");
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\nresolver = \"2\"\n",
    )
    .expect("write workspace manifest");
    for member in ["crates/a", "crates/b"] {
        let src = root.join(member).join("src");
        fs::create_dir_all(&src).expect("member src");
        let name = member.rsplit('/').next().expect("member name");
        fs::write(
            src.join("../Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        )
        .expect("write member manifest");
        fs::write(src.join("lib.rs"), "#[test]\nfn t_one() {}\n").expect("write member lib");
    }
    let req = request(&["src/lib.rs"]);
    let run = run_cargo_test_collection(&toolchain, &root, &req, Duration::from_secs(30));
    assert_eq!(run.status, RustNativeRunStatus::Failed, "{run:?}");
    assert_eq!(run.total_tests, None, "{run:?}");
    let reason = run.reason.as_deref().unwrap_or_default();
    assert!(reason.contains("single package"), "{run:?}");
    let _ = fs::remove_dir_all(&root);
}

fn write_fixture(root: &Path, lib_text: &str) {
    fs::create_dir_all(root.join("src")).expect("src dir");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"collection-fixture\"\nversion = \"0.1.0\"\n\
             edition = \"2021\"\n\n[workspace]\n",
    )
    .expect("write manifest");
    fs::write(root.join("src/lib.rs"), lib_text).expect("write lib");
}

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.tmp");
    fs::create_dir_all(&base).expect("create scratch base");
    for _ in 0..100 {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!(
            "cargo-test-{label}-{}-{counter}-{nanos}",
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
