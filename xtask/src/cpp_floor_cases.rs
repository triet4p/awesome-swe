//! Cases for the C++ floor gate: real fixture commits whose
//! base declares the C++ floor (one CMake project, the core
//! and util units over a shared directory, the pinned lock,
//! and its own workflow path), judged by the real binary in
//! protected-inputs mode and through `doctor --coverage`.
//! Heads are independent commits over the base (or over a
//! variant base where the variant itself is the fixture)
//! changing only the predicate under proof, so a red case
//! cannot pass through another case's blocker.

use std::ffi::OsString;

use serde_json::Value;

use crate::cpp_floor::{
    assert_cpp_row_covered, assert_cpp_row_gap, assert_doctor_cpp_clean, assert_error_finding_at,
    assert_finding_at, assert_run_contains, assert_run_version, cpp_clang_version,
    cpp_ctest_version, write_cpp_floor_base,
};
use crate::java_floor::assert_no_run;
use crate::pilot_policy_cases::mutate;
use crate::protected_inputs::head_with;
use crate::python_floor::{
    assert_finding, assert_finding_count, assert_no_findings, assert_reason_contains,
    assert_run_status, check_floor_at, doctor_coverage_at, tracked, tracked_text,
};
use crate::release_support::{GitRepo, Services, Suite, findings_by_rule, parse_json};

const POLICY_PATH: &str = ".swe/policy.toml";
const CPP_WORKFLOW: &str = ".github/workflows/fixture-cpp-stage.yml";
const LOCK_PATH: &str = "tools/cpp-floor.lock";
const RECIPE_PATH: &str = "native/CMakeLists.txt";
const ANSWER_CPP: &str = "native/core/answer.cpp";
const B_H: &str = "native/core/b.h";
const SHARED_H: &str = "native/common/shared.h";
const UTIL_CPP: &str = "native/util/util.cpp";
const EXTRA_CPP: &str = "native/core/extra.cpp";
const CPP_RUN_TOOLS: [&str; 7] = [
    "cfg-002:cpp-toolchain",
    "dep-001:cpp-include-graph",
    "sup-001:cpp-suppression",
    "clang-format",
    "clang++",
    "clang-tidy",
    "ctest",
];

pub(crate) fn run_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let fixture_rels = [
        "fixtures/cpp-floor/base/.swe/policy.toml",
        "fixtures/cpp-floor/base/.github/workflows/fixture-cpp-stage.yml",
        "fixtures/cpp-floor/base/native/CMakeLists.txt",
        "fixtures/cpp-floor/base/native/core/answer.h",
        "fixtures/cpp-floor/base/native/core/b.h",
        "fixtures/cpp-floor/base/native/core/answer.cpp",
        "fixtures/cpp-floor/base/native/core/b.cpp",
        "fixtures/cpp-floor/base/native/common/shared.h",
        "fixtures/cpp-floor/base/native/util/util.h",
        "fixtures/cpp-floor/base/native/util/util.cpp",
        "fixtures/cpp-floor/red/native/core/b.h",
        "fixtures/cpp-floor/green/native/core/b.h",
        "tools/cpp-floor.lock",
    ];
    let mut fixtures_before: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_before.push(tracked(services, rel)?);
    }
    let text = |rel: &str| tracked_text(services, rel);
    let clang_version = cpp_clang_version(services)?;
    let ctest_version = cpp_ctest_version(services)?;

    let answer_cpp = text("fixtures/cpp-floor/base/native/core/answer.cpp")?;
    let answer_line = "int answer() { return b_value() + shared_value(); }\n";
    let clean_answer = mutate(
        &answer_cpp,
        answer_line,
        "// Computed.\nint answer() { return b_value() + shared_value(); }\n",
        "base answer.cpp body",
    )?;
    let nolint_answer = mutate(
        &answer_cpp,
        answer_line,
        "int answer() { return b_value() + shared_value(); } // NOLINT\n",
        "base answer.cpp body",
    )?;
    let named_answer = mutate(
        &answer_cpp,
        answer_line,
        "int answer() {\n  return b_value() + shared_value(); // NOLINT(modernize-use-nullptr)\n}\n",
        "base answer.cpp body",
    )?;
    let literal_answer = mutate(
        &answer_cpp,
        answer_line,
        "const char *sample_text() { return \"// NOLINT\"; }\n\
         int answer() { return b_value() + shared_value(); }\n",
        "base answer.cpp body",
    )?;
    let format_answer = mutate(
        &answer_cpp,
        answer_line,
        "int answer() {  return b_value() + shared_value(); }\n",
        "base answer.cpp body",
    )?;
    let compiler_answer = mutate(
        &answer_cpp,
        answer_line,
        "int answer() { return \"answer\"; }\n",
        "base answer.cpp body",
    )?;
    let tidy_answer = mutate(
        &answer_cpp,
        "#include \"common/shared.h\"\n",
        "#include \"common/shared.h\"\n#include <cstddef>\n\nint *ptr_entry() { return NULL; }\n",
        "base answer.cpp includes",
    )?;
    let recipe = text("fixtures/cpp-floor/base/native/CMakeLists.txt")?;
    let zero_recipe = mutate(
        &recipe,
        "add_test(NAME smoke COMMAND ${CMAKE_COMMAND} -E false)\n",
        "",
        "fixture recipe test registration",
    )?;
    let broken_recipe = "cmake_minimum_required(VERSION 9.9)\nproject(cpp_floor_fixture CXX)\n";
    let workflow = text("fixtures/cpp-floor/base/.github/workflows/fixture-cpp-stage.yml")?;
    let drifted_workflow = mutate(
        &workflow,
        "id: ctest",
        "id: ctest-unit",
        "fixture workflow step id",
    )?;
    let lock = text("tools/cpp-floor.lock")?;
    let drifted_lock = mutate(
        &lock,
        "clang = \"19.1.1\"",
        "clang = \"0.0.0\"",
        "fixture Clang pin",
    )?;
    let shared_h = text("fixtures/cpp-floor/base/native/common/shared.h")?;
    let shared_comment = mutate(
        &shared_h,
        "inline int shared_value() {",
        "// Shared.\ninline int shared_value() {",
        "base shared.h body",
    )?;
    let red_b_h = tracked(services, "fixtures/cpp-floor/red/native/core/b.h")?;
    let green_b_h = tracked(services, "fixtures/cpp-floor/green/native/core/b.h")?;
    let missing_llvm = services.scratch_root.join("missing-llvm");
    let missing_llvm_os: OsString = missing_llvm.clone().into_os_string();
    let no_tool = [("LLVM_HOME", missing_llvm_os)];

    // -------------------------------------------------------------
    // Fixture repository: the base declares the C++ floor on
    // its own workflow path, with the core and util units over
    // the shared header directory.
    // -------------------------------------------------------------
    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "cpp-floor")?;
    write_cpp_floor_base(services, &repo)?;
    let base = repo.commit_all("fixture base")?;

    // Clean pair: one comment over a measured translation
    // unit. Every C++ leg completes; the measured test exists
    // only as a listing whose body would fail if it ran.
    let clean_head = head_with(&repo, &base, "computed answer", |repo| {
        repo.write(ANSWER_CPP, clean_answer.as_bytes())
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "clean", &base, &clean_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("clean-exit", exit, 0, "");
        for rule in ["DEP-001", "TST-006", "SUP-001", "CFG-002"] {
            assert_no_findings(suite, "clean", report, rule);
        }
        for tool in CPP_RUN_TOOLS {
            assert_run_status(suite, "clean", report, tool, "completed");
        }
        assert_run_version(
            suite,
            "clean",
            report,
            "cfg-002:cpp-toolchain",
            &clang_version,
        );
        assert_run_version(suite, "clean", report, "ctest", &ctest_version);
        assert_run_contains(
            suite,
            "clean",
            report,
            "dep-001:cpp-include-graph",
            "requested",
            "unit:core",
        );
        assert_run_contains(suite, "clean", report, "ctest", "targets", "unit:core");
        assert_run_contains(
            suite,
            "clean",
            report,
            "clang-format",
            "targets",
            ANSWER_CPP,
        );
    }

    // Red graph pair: the new b.h -> answer.h edge closes the
    // cycle the base answer.h -> b.h edge opened, under
    // intact guards and a compiling native leg.
    let cycle_head = head_with(&repo, &base, "closing include cycle", |repo| {
        repo.write(B_H, &red_b_h)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "cycle", &base, &cycle_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("cycle-exit", exit, 1, "");
        assert_finding(suite, "cycle", report, "DEP-001", B_H, 3, "cycle");
        assert_finding_count(suite, "cycle", report, "DEP-001", 1);
        assert_run_status(
            suite,
            "cycle",
            report,
            "dep-001:cpp-include-graph",
            "completed",
        );
        assert_run_status(suite, "cycle", report, "clang++", "completed");
    }

    // Near-miss graph pair: the new b.h -> gamma.h edge
    // closes no cycle.
    let acyclic_head = head_with(&repo, &base, "acyclic include edge", |repo| {
        repo.write(B_H, &green_b_h)
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "acyclic", &base, &acyclic_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("acyclic-exit", exit, 0, "");
        assert_no_findings(suite, "acyclic", report, "DEP-001");
    }

    // Broad suppression on a changed line blocks at its span;
    // the named form and directive-like literal text pass.
    let nolint_head = head_with(&repo, &base, "bare suppression", |repo| {
        repo.write(ANSWER_CPP, nolint_answer.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "nolint", &base, &nolint_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("nolint-exit", exit, 1, "");
        assert_finding(
            suite,
            "nolint",
            report,
            "SUP-001",
            ANSWER_CPP,
            4,
            "broad lint suppression",
        );
        assert_finding_count(suite, "nolint", report, "SUP-001", 1);
        let hits = findings_by_rule(report, "SUP-001");
        suite.check(
            "nolint-column",
            hits.first()
                .and_then(|hit| hit.get("column").and_then(Value::as_i64))
                == Some(56),
            &format!("expected SUP-001 at column 56; findings: {hits:?}"),
        );
        assert_run_status(
            suite,
            "nolint",
            report,
            "sup-001:cpp-suppression",
            "completed",
        );
    }

    let named_head = head_with(&repo, &base, "named suppression", |repo| {
        repo.write(ANSWER_CPP, named_answer.as_bytes())
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "named", &base, &named_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("named-exit", exit, 0, "");
        assert_no_findings(suite, "named", report, "SUP-001");
    }

    let literal_head = head_with(&repo, &base, "directive-like literal", |repo| {
        repo.write(ANSWER_CPP, literal_answer.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "literal", &base, &literal_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("literal-exit", exit, 0, "");
        assert_no_findings(suite, "literal", report, "SUP-001");
    }

    // Native legs, each measured independently: format drift,
    // a compiler error, and a tidy-only diagnostic over a
    // source the compiler accepts.
    let format_head = head_with(&repo, &base, "format drift", |repo| {
        repo.write(ANSWER_CPP, format_answer.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "format", &base, &format_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("format-exit", exit, 1, "");
        assert_finding_count(suite, "format", report, "clang-format", 1);
        assert_run_status(suite, "format", report, "clang-format", "completed");
        assert_no_findings(suite, "format", report, "DEP-001");
        assert_no_findings(suite, "format", report, "TST-006");
        assert_no_findings(suite, "format", report, "SUP-001");
    }

    let compiler_head = head_with(&repo, &base, "compiler diagnostic", |repo| {
        repo.write(ANSWER_CPP, compiler_answer.as_bytes())
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "compiler",
        &base,
        &compiler_head,
        &[],
    )?;
    if let Some(report) = &report {
        // The compiler leg measures the error independently;
        // clang-tidy cannot measure an ill-typed translation
        // unit, so its run fails and incomplete (`2`) outranks
        // the measured blocker while keeping the finding.
        suite.expect_exit("compiler-exit", exit, 2, "");
        assert_error_finding_at(suite, "compiler", report, ANSWER_CPP);
        assert_run_status(suite, "compiler", report, "clang++", "completed");
        assert_run_status(suite, "compiler", report, "clang-tidy", "failed");
        assert_reason_contains(suite, "compiler", report, "tidy");
        assert_no_findings(suite, "compiler", report, "DEP-001");
        assert_no_findings(suite, "compiler", report, "TST-006");
        assert_no_findings(suite, "compiler", report, "SUP-001");
        assert_no_findings(suite, "compiler", report, "CFG-002");
    }

    let tidy_head = head_with(&repo, &base, "tidy diagnostic", |repo| {
        repo.write(ANSWER_CPP, tidy_answer.as_bytes())
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "tidy", &base, &tidy_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("tidy-exit", exit, 1, "");
        assert_finding(
            suite,
            "tidy",
            report,
            "modernize-use-nullptr",
            ANSWER_CPP,
            5,
            "nullptr",
        );
        assert_finding_count(suite, "tidy", report, "modernize-use-nullptr", 1);
        assert_run_status(suite, "tidy", report, "clang-tidy", "completed");
        assert_run_status(suite, "tidy", report, "clang++", "completed");
        assert_no_findings(suite, "tidy", report, "DEP-001");
        assert_no_findings(suite, "tidy", report, "TST-006");
        assert_no_findings(suite, "tidy", report, "SUP-001");
    }

    // Scope attribution: the changed shared header is owned
    // by both units, so both units are requested, the
    // unchanged util translation unit is measured, and the
    // collection credits both units.
    let shared_head = head_with(&repo, &base, "shared header note", |repo| {
        repo.write(SHARED_H, shared_comment.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "shared", &base, &shared_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("shared-exit", exit, 0, "");
        assert_run_contains(
            suite,
            "shared",
            report,
            "dep-001:cpp-include-graph",
            "requested",
            "unit:core",
        );
        assert_run_contains(
            suite,
            "shared",
            report,
            "dep-001:cpp-include-graph",
            "requested",
            "unit:util",
        );
        assert_run_contains(suite, "shared", report, "clang-format", "targets", UTIL_CPP);
        assert_run_contains(suite, "shared", report, "ctest", "targets", "unit:util");
    }

    // Partial database: a changed translation unit the recipe
    // never declares has no compile context. The check is
    // incomplete (`2`) and claims neither a cycle nor a zero.
    let partial_head = head_with(&repo, &base, "undeclared translation unit", |repo| {
        repo.write(EXTRA_CPP, b"int extra() { return 1; }\n")
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "partial", &base, &partial_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("partial-exit", exit, 2, "");
        assert_run_status(
            suite,
            "partial",
            report,
            "dep-001:cpp-include-graph",
            "failed",
        );
        assert_run_status(suite, "partial", report, "ctest", "failed");
        assert_no_findings(suite, "partial", report, "DEP-001");
        assert_no_findings(suite, "partial", report, "TST-006");
        assert_reason_contains(suite, "partial", report, "compile context");
    }

    // Unconfigurable head recipe: no database can be built,
    // so nothing was listed and the stage is incomplete,
    // never a measured zero. The recipe edit itself is
    // protected drift at the base recipe path.
    let broken_head = head_with(&repo, &base, "unconfigurable recipe", |repo| {
        repo.write(RECIPE_PATH, broken_recipe.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "broken", &base, &broken_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("broken-exit", exit, 2, "");
        assert_run_status(suite, "broken", report, "ctest", "failed");
        assert_no_findings(suite, "broken", report, "TST-006");
        assert_finding_at(suite, "broken", report, "CFG-001", RECIPE_PATH);
    }

    // Missing pinned tool in the child: the suite preflight
    // proved the toolchain, but this child points LLVM_HOME
    // at a missing directory, so its own verdict is `2` with
    // the pin run missing — and a measured suppression
    // finding from the same head is still recorded.
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "missing-tool",
        &base,
        &clean_head,
        &no_tool,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("missing-tool-exit", exit, 2, "");
        assert_run_status(
            suite,
            "missing-tool",
            report,
            "cfg-002:cpp-toolchain",
            "missing_tool",
        );
        assert_no_findings(suite, "missing-tool", report, "SUP-001");
    }
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "missing-tool-finding",
        &base,
        &nolint_head,
        &no_tool,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("missing-tool-finding-exit", exit, 2, "");
        assert_run_status(
            suite,
            "missing-tool-finding",
            report,
            "cfg-002:cpp-toolchain",
            "missing_tool",
        );
        assert_finding_count(suite, "missing-tool-finding", report, "SUP-001", 1);
    }

    // Head-side pin edit: effective authority stays the base
    // pin, so the legs complete and no pin finding fires; the
    // edit itself is protected drift at the lock path.
    let pin_edit_head = head_with(&repo, &base, "head pin edit", |repo| {
        repo.write(LOCK_PATH, drifted_lock.as_bytes())?;
        repo.write(ANSWER_CPP, clean_answer.as_bytes())
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "pin-edit",
        &base,
        &pin_edit_head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("pin-edit-exit", exit, 1, "");
        assert_no_findings(suite, "pin-edit", report, "CFG-002");
        assert_run_status(
            suite,
            "pin-edit",
            report,
            "cfg-002:cpp-toolchain",
            "completed",
        );
        assert_finding_at(suite, "pin-edit", report, "CFG-001", LOCK_PATH);
    }

    // Doctor over the clean pair: exactly the three C++ axes,
    // each covered by its own run's evidence.
    let out = doctor_coverage_at(services, &repo, &base, &clean_head, &[])?;
    suite.expect_exit("doctor-clean-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-clean", &out.stdout) {
        assert_doctor_cpp_clean(suite, "doctor-clean", &report, ANSWER_CPP);
        let rows = report
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        suite.check(
            "doctor-clean-row-count",
            rows.len() == 3,
            &format!("expected exactly three C++ rows; rows: {rows:?}"),
        );
    }

    // Doctor over the partial-database pair: the graph and
    // stage axes gap by name even though native runs over the
    // measured units completed.
    let out = doctor_coverage_at(services, &repo, &base, &partial_head, &[])?;
    suite.expect_exit("doctor-partial-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-partial", &out.stdout) {
        assert_cpp_row_gap(
            suite,
            "doctor-partial",
            &report,
            "DEP-001",
            "compile context",
        );
        assert_cpp_row_gap(
            suite,
            "doctor-partial",
            &report,
            "TST-006",
            "compile context",
        );
        assert_cpp_row_covered(suite, &report, "SUP-001", &[EXTRA_CPP], &[EXTRA_CPP]);
    }

    // -------------------------------------------------------------
    // Variant bases: measured zero, an unchanged legacy cycle,
    // stage-mapping drift, a drifted pin, a legacy broad
    // suppression, and no declaration at all.
    // -------------------------------------------------------------
    let zero_repo = GitRepo::create(&services.git_exe, &services.scratch_root, "cpp-floor-zero")?;
    write_cpp_floor_base(services, &zero_repo)?;
    zero_repo.write(RECIPE_PATH, zero_recipe.as_bytes())?;
    let zero_base = zero_repo.commit_all("zero fixture base")?;
    let zero_head = head_with(&zero_repo, &zero_base, "computed answer", |repo| {
        repo.write(ANSWER_CPP, clean_answer.as_bytes())
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &zero_repo,
        "zero",
        &zero_base,
        &zero_head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("zero-exit", exit, 1, "");
        assert_finding(
            suite,
            "zero",
            report,
            "TST-006",
            CPP_WORKFLOW,
            1,
            "collected zero",
        );
        assert_finding_count(suite, "zero", report, "TST-006", 1);
        assert_run_status(suite, "zero", report, "ctest", "completed");
    }
    let out = doctor_coverage_at(services, &zero_repo, &zero_base, &zero_head, &[])?;
    suite.expect_exit("doctor-zero-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-zero", &out.stdout) {
        assert_cpp_row_gap(suite, "doctor-zero", &report, "TST-006", "collected zero");
        assert_cpp_row_covered(suite, &report, "DEP-001", &["unit:core"], &[ANSWER_CPP]);
        assert_cpp_row_covered(suite, &report, "SUP-001", &[ANSWER_CPP], &[ANSWER_CPP]);
    }

    let legacy_repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "cpp-floor-legacy",
    )?;
    write_cpp_floor_base(services, &legacy_repo)?;
    legacy_repo.write(B_H, &red_b_h)?;
    let legacy_base = legacy_repo.commit_all("legacy cycle base")?;
    let legacy_head = head_with(&legacy_repo, &legacy_base, "computed answer", |repo| {
        repo.write(ANSWER_CPP, clean_answer.as_bytes())
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &legacy_repo,
        "legacy-cycle",
        &legacy_base,
        &legacy_head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("legacy-cycle-exit", exit, 0, "");
        assert_no_findings(suite, "legacy-cycle", report, "DEP-001");
    }

    let legacy_suppression_answer = mutate(
        &nolint_answer,
        "int answer() { return b_value() + shared_value(); } // NOLINT\n",
        "// Computed.\nint answer() { return b_value() + shared_value(); } // NOLINT\n",
        "legacy answer.cpp body",
    )?;
    let suppression_repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "cpp-floor-suppression",
    )?;
    write_cpp_floor_base(services, &suppression_repo)?;
    suppression_repo.write(ANSWER_CPP, nolint_answer.as_bytes())?;
    let suppression_base = suppression_repo.commit_all("legacy suppression base")?;
    let suppression_head = head_with(
        &suppression_repo,
        &suppression_base,
        "computed answer",
        |repo| repo.write(ANSWER_CPP, legacy_suppression_answer.as_bytes()),
    )?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &suppression_repo,
        "legacy-suppression",
        &suppression_base,
        &suppression_head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("legacy-suppression-exit", exit, 0, "");
        assert_no_findings(suite, "legacy-suppression", report, "SUP-001");
    }

    let mapping_repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "cpp-floor-mapping",
    )?;
    write_cpp_floor_base(services, &mapping_repo)?;
    mapping_repo.write(CPP_WORKFLOW, drifted_workflow.as_bytes())?;
    let mapping_base = mapping_repo.commit_all("drifted mapping base")?;
    let mapping_head = head_with(&mapping_repo, &mapping_base, "computed answer", |repo| {
        repo.write(ANSWER_CPP, clean_answer.as_bytes())
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &mapping_repo,
        "mapping",
        &mapping_base,
        &mapping_head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("mapping-exit", exit, 1, "");
        assert_finding(
            suite,
            "mapping",
            report,
            "TST-006",
            CPP_WORKFLOW,
            1,
            "not mapped",
        );
        assert_finding_count(suite, "mapping", report, "TST-006", 1);
        assert_run_status(suite, "mapping", report, "ctest", "completed");
    }

    let pin_repo = GitRepo::create(&services.git_exe, &services.scratch_root, "cpp-floor-pin")?;
    write_cpp_floor_base(services, &pin_repo)?;
    pin_repo.write(LOCK_PATH, drifted_lock.as_bytes())?;
    let pin_base = pin_repo.commit_all("drifted pin base")?;
    let pin_head = head_with(&pin_repo, &pin_base, "bare suppression", |repo| {
        repo.write(ANSWER_CPP, nolint_answer.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &pin_repo, "pin", &pin_base, &pin_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("pin-exit", exit, 2, "");
        assert_finding_at(suite, "pin", report, "CFG-002", LOCK_PATH);
        assert_run_status(
            suite,
            "pin",
            report,
            "cfg-002:cpp-toolchain",
            "version_mismatch",
        );
        assert_finding_count(suite, "pin", report, "SUP-001", 1);
        assert_run_status(suite, "pin", report, "ctest", "failed");
    }

    let undeclared_repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "cpp-floor-undeclared",
    )?;
    write_cpp_floor_base(services, &undeclared_repo)?;
    undeclared_repo.write(POLICY_PATH, b"enabled = true\nstrict = false\n")?;
    let undeclared_base = undeclared_repo.commit_all("undeclared base")?;
    let cpp_policy = text("fixtures/cpp-floor/base/.swe/policy.toml")?;
    let undeclared_head = head_with(&undeclared_repo, &undeclared_base, "head opt-in", |repo| {
        repo.write(POLICY_PATH, cpp_policy.as_bytes())?;
        repo.write(ANSWER_CPP, nolint_answer.as_bytes())
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &undeclared_repo,
        "undeclared",
        &undeclared_base,
        &undeclared_head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("undeclared-exit", exit, 1, "");
        for tool in CPP_RUN_TOOLS {
            assert_no_run(suite, "undeclared", report, tool);
        }
        assert_no_findings(suite, "undeclared", report, "CFG-002");
        assert_no_findings(suite, "undeclared", report, "SUP-001");
        assert_finding_at(suite, "undeclared", report, "CFG-001", POLICY_PATH);
    }
    let out = doctor_coverage_at(
        services,
        &undeclared_repo,
        &undeclared_base,
        &undeclared_head,
        &[],
    )?;
    suite.expect_exit("doctor-undeclared-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-undeclared", &out.stdout) {
        let cpp_rows = report
            .get("rows")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter(|row| row.get("language").and_then(Value::as_str) == Some("cpp"))
                    .count()
            })
            .unwrap_or_default();
        suite.check(
            "doctor-undeclared-rows",
            cpp_rows == 0,
            &format!("expected no C++ rows without a base declaration; rows: {report}"),
        );
    }

    let mut fixtures_after: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_after.push(tracked(services, rel)?);
    }
    suite.check(
        "fixtures-unchanged",
        fixtures_after == fixtures_before,
        "tracked fixture bytes changed during the suite",
    );
    Ok(())
}
