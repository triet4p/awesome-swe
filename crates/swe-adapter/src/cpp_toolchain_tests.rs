use super::*;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn real_llvm_home() -> PathBuf {
    env_home("LLVM_HOME").expect("LLVM_HOME must be set for real C++ tests")
}

fn real_cmake_home() -> PathBuf {
    env_home("CMAKE_HOME").expect("CMAKE_HOME must be set for real C++ tests")
}

fn real_ninja_home() -> PathBuf {
    env_home("NINJA_HOME").expect("NINJA_HOME must be set for real C++ tests")
}

fn real_llvm_bin() -> PathBuf {
    real_llvm_home().join("bin")
}

fn pin_with_clang(version: &str) -> CppToolchainPin {
    CppToolchainPin {
        clang: version.to_string(),
        ..embedded_pin().expect("embedded pin parses")
    }
}

fn pin_with_cmake(version: &str) -> CppToolchainPin {
    CppToolchainPin {
        cmake: version.to_string(),
        ..embedded_pin().expect("embedded pin parses")
    }
}

fn pin_with_ninja(version: &str) -> CppToolchainPin {
    CppToolchainPin {
        ninja: version.to_string(),
        ..embedded_pin().expect("embedded pin parses")
    }
}

#[test]
fn parse_embedded_lock_and_rejects_malformed() {
    let pin = embedded_pin().expect("embedded pin parses");
    for token in [
        &pin.clang,
        &pin.clang_format,
        &pin.clang_tidy,
        &pin.cmake,
        &pin.ctest,
        &pin.ninja,
        &pin.generator,
    ] {
        assert!(pin_token(&format!("\"{token}\"")).is_some());
    }
    for text in [
        // Missing ninja pin.
        "clang = \"1\"\nclang_format = \"1\"\nclang_tidy = \"1\"\ncmake = \"1\"\nctest = \"1\"\ngenerator = \"Ninja\"\n",
        // Duplicate clang pin.
        "clang = \"1\"\nclang = \"1\"\nclang_format = \"1\"\nclang_tidy = \"1\"\ncmake = \"1\"\nctest = \"1\"\nninja = \"1\"\ngenerator = \"Ninja\"\n",
        // Unknown pin.
        "clang = \"1\"\nclang_format = \"1\"\nclang_tidy = \"1\"\ncmake = \"1\"\nctest = \"1\"\nninja = \"1\"\ngenerator = \"Ninja\"\nspotbugs = \"1\"\n",
        // Unquoted value.
        "clang = 1\nclang_format = \"1\"\nclang_tidy = \"1\"\ncmake = \"1\"\nctest = \"1\"\nninja = \"1\"\ngenerator = \"Ninja\"\n",
        // Whitespace inside the token.
        "clang = \"1 beta\"\nclang_format = \"1\"\nclang_tidy = \"1\"\ncmake = \"1\"\nctest = \"1\"\nninja = \"1\"\ngenerator = \"Ninja\"\n",
    ] {
        let err = parse_cpp_pin_lock(text).expect_err("malformed lock rejected");
        assert_eq!(err.status, CppProbeStatus::Failed, "{text}");
    }
}

#[test]
fn resolve_real_pinned_toolchain() {
    let pin = embedded_pin().expect("embedded pin parses");
    let toolchain = CppToolchain::resolve_with(
        &pin,
        Some(&real_llvm_home()),
        Some(&real_cmake_home()),
        Some(&real_ninja_home()),
        &[],
    )
    .expect("pinned C++ toolchain resolves");
    for executable in [
        toolchain.clang_executable(),
        toolchain.clangxx_executable(),
        toolchain.clang_format_executable(),
        toolchain.clang_tidy_executable(),
        toolchain.cmake_executable(),
        toolchain.ctest_executable(),
        toolchain.ninja_executable(),
    ] {
        assert!(
            executable.is_absolute(),
            "{} is absolute",
            executable.display()
        );
        assert!(executable.is_file(), "{} exists", executable.display());
    }
    assert_eq!(toolchain.clang_version(), pin.clang);
    assert_eq!(toolchain.clang_format_version(), pin.clang_format);
    assert_eq!(toolchain.clang_tidy_version(), pin.clang_tidy);
    assert_eq!(toolchain.cmake_version(), pin.cmake);
    assert_eq!(toolchain.ctest_version(), pin.ctest);
    assert_eq!(toolchain.ninja_version(), pin.ninja);
    assert_eq!(toolchain.generator(), pin.generator);
    let llvm_bin = toolchain.clangxx_executable().parent().expect("llvm bin");
    for executable in [
        toolchain.clang_executable(),
        toolchain.clang_format_executable(),
        toolchain.clang_tidy_executable(),
    ] {
        assert_eq!(
            executable.parent(),
            Some(llvm_bin),
            "Clang tools share the probed clang++ bin directory"
        );
    }
    assert_eq!(
        toolchain.ctest_executable().parent(),
        toolchain.cmake_executable().parent(),
        "ctest shares the probed cmake bin directory"
    );
    // The probed tool is the called tool: invoking the stored
    // paths again reproduces the pinned versions.
    for (exe, name, expected, parse) in [
        (
            toolchain.clang_executable(),
            "clang",
            pin.clang.as_str(),
            parse_versioned_name as fn(&str, &str) -> Option<String>,
        ),
        (
            toolchain.clangxx_executable(),
            "clang",
            pin.clang.as_str(),
            parse_versioned_name as fn(&str, &str) -> Option<String>,
        ),
        (
            toolchain.clang_format_executable(),
            "clang-format",
            pin.clang_format.as_str(),
            parse_versioned_name as fn(&str, &str) -> Option<String>,
        ),
        (
            toolchain.clang_tidy_executable(),
            "clang-tidy",
            pin.clang_tidy.as_str(),
            parse_llvm_version as fn(&str, &str) -> Option<String>,
        ),
        (
            toolchain.cmake_executable(),
            "cmake",
            pin.cmake.as_str(),
            parse_versioned_name as fn(&str, &str) -> Option<String>,
        ),
        (
            toolchain.ctest_executable(),
            "ctest",
            pin.ctest.as_str(),
            parse_versioned_name as fn(&str, &str) -> Option<String>,
        ),
        (
            toolchain.ninja_executable(),
            "ninja",
            pin.ninja.as_str(),
            parse_bare_version as fn(&str, &str) -> Option<String>,
        ),
    ] {
        let output = run_version_probe(exe).expect("stored path spawns");
        assert_eq!(output.status.code(), Some(0), "{} --version", exe.display());
        assert_eq!(
            parse(&String::from_utf8_lossy(&output.stdout), name).as_deref(),
            Some(expected),
            "{} reports the pinned version",
            exe.display()
        );
    }
    // Environment-detection entry point resolves the same pins.
    let via_env = CppToolchain::resolve(&pin).expect("env toolchain resolves");
    assert_eq!(via_env.clang_version(), pin.clang);
    assert_eq!(via_env.cmake_version(), pin.cmake);
    assert_eq!(via_env.ninja_version(), pin.ninja);
}

#[test]
fn wrong_clang_pin_is_version_mismatch() {
    let err = CppToolchain::resolve_with(
        &pin_with_clang("0.0.0"),
        Some(&real_llvm_home()),
        Some(&real_cmake_home()),
        Some(&real_ninja_home()),
        &[],
    )
    .expect_err("wrong Clang pin mismatches");
    assert_eq!(err.status, CppProbeStatus::VersionMismatch, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_CLANG));
    assert_eq!(
        err.observed.as_deref(),
        Some(embedded_pin().unwrap().clang.as_str())
    );
}

#[test]
fn wrong_cmake_pin_is_version_mismatch() {
    let err = CppToolchain::resolve_with(
        &pin_with_cmake("0.0.0"),
        Some(&real_llvm_home()),
        Some(&real_cmake_home()),
        Some(&real_ninja_home()),
        &[],
    )
    .expect_err("wrong CMake pin mismatches");
    assert_eq!(err.status, CppProbeStatus::VersionMismatch, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_CMAKE));
    assert_eq!(
        err.observed.as_deref(),
        Some(embedded_pin().unwrap().cmake.as_str())
    );
}

#[test]
fn wrong_ninja_pin_is_version_mismatch() {
    let err = CppToolchain::resolve_with(
        &pin_with_ninja("0.0.0"),
        Some(&real_llvm_home()),
        Some(&real_cmake_home()),
        Some(&real_ninja_home()),
        &[],
    )
    .expect_err("wrong Ninja pin mismatches");
    assert_eq!(err.status, CppProbeStatus::VersionMismatch, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_NINJA));
    assert_eq!(
        err.observed.as_deref(),
        Some(embedded_pin().unwrap().ninja.as_str())
    );
}

#[test]
fn first_candidate_wrong_version_never_falls_back() {
    // Stand-in Clang tools whose `--version` output is not a
    // Clang version, placed first, with the real pinned suite
    // later in the same entries: the first candidate is
    // authoritative and its failure is terminal.
    let stand_in = unique_temp_dir("wrong-clang");
    let cmake_exe = find_in_dir(&real_cmake_home().join("bin"), "cmake")
        .expect("real cmake locates for stand-in copies");
    for stem in ["clang++", "clang", "clang-format", "clang-tidy"] {
        copy_as_named(&stand_in, stem, &cmake_exe);
    }
    let err = CppToolchain::resolve_with(
        &embedded_pin().unwrap(),
        None,
        Some(&real_cmake_home()),
        Some(&real_ninja_home()),
        &[stand_in.clone(), real_llvm_bin()],
    )
    .expect_err("first candidate failure is terminal");
    assert_eq!(err.status, CppProbeStatus::VersionMismatch, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_CLANG), "{err:?}");
    let _ = fs::remove_dir_all(&stand_in);
}

#[test]
fn missing_sibling_beside_anchor_is_terminal() {
    // A working anchor executable with no `clang` beside it:
    // the missing sibling is reported, never another copy.
    let root = unique_temp_dir("no-sibling");
    let bin = root.join("bin");
    fs::create_dir(&bin).expect("stand-in bin dir");
    let cmake_exe = find_in_dir(&real_cmake_home().join("bin"), "cmake")
        .expect("real cmake locates for stand-in copies");
    copy_as_named(&bin, "clang++", &cmake_exe);
    let err = CppToolchain::resolve_with(
        &embedded_pin().unwrap(),
        Some(&root),
        Some(&real_cmake_home()),
        Some(&real_ninja_home()),
        &[real_llvm_bin()],
    )
    .expect_err("missing sibling beside clang++ is terminal");
    assert_eq!(err.status, CppProbeStatus::MissingTool, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_CLANG), "{err:?}");
    assert!(
        err.reason.contains("beside clang++"),
        "reason names the anchor: {}",
        err.reason
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn missing_llvm_home_is_distinct() {
    let empty = unique_temp_dir("no-llvm");
    // A given home is authoritative even when the real suite is
    // present on the supplied entries.
    let err = CppToolchain::resolve_with(
        &embedded_pin().unwrap(),
        Some(&empty),
        Some(&real_cmake_home()),
        Some(&real_ninja_home()),
        &[real_llvm_bin()],
    )
    .expect_err("LLVM_HOME without clang++ is a missing Clang");
    assert_eq!(err.status, CppProbeStatus::MissingTool, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_CLANG));
    let _ = fs::remove_dir_all(&empty);

    let err = CppToolchain::resolve_with(
        &embedded_pin().unwrap(),
        None,
        Some(&real_cmake_home()),
        Some(&real_ninja_home()),
        &[],
    )
    .expect_err("no Clang anywhere is a missing Clang");
    assert_eq!(err.status, CppProbeStatus::MissingTool, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_CLANG));
}

#[test]
fn missing_cmake_home_is_distinct() {
    let empty = unique_temp_dir("no-cmake");
    let err = CppToolchain::resolve_with(
        &embedded_pin().unwrap(),
        Some(&real_llvm_home()),
        Some(&empty),
        Some(&real_ninja_home()),
        &[],
    )
    .expect_err("CMAKE_HOME without cmake is a missing CMake");
    assert_eq!(err.status, CppProbeStatus::MissingTool, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_CMAKE));
    let _ = fs::remove_dir_all(&empty);
}

#[test]
fn missing_ninja_is_distinct() {
    let err = CppToolchain::resolve_with(
        &embedded_pin().unwrap(),
        Some(&real_llvm_home()),
        Some(&real_cmake_home()),
        None,
        &[],
    )
    .expect_err("no Ninja anywhere is a missing Ninja");
    assert_eq!(err.status, CppProbeStatus::MissingTool, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_NINJA));
}

fn copy_as_named(dir: &Path, stem: &str, source: &Path) {
    let name = executable_candidates(stem)
        .into_iter()
        .next()
        .expect("a candidate name");
    fs::copy(source, dir.join(name)).expect("stand-in executable copy");
}

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    for _ in 0..100 {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!(
            "aw-swe-cpp-toolchain-test-{label}-{}-{counter}-{nanos}",
            std::process::id()
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("could not create test dir {}: {err}", dir.display()),
        }
    }
    panic!("could not create a unique test dir for {label}");
}
