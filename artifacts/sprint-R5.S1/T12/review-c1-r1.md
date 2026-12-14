# Evidence Review — R5.S1.T12 remediation (cycle C1, round 1)

- **task_id:** `R5|S1|T12|1`
- **attempt_id:** `T12-C1-R1`
- **agent_id:** `R5S1T12R1`
- **Worker:** `R5S1T12A1`, attempt `T12-a1`
- **Worker artifact:** `artifacts/R5.S1.T12-attempt1-summary.md`
- **Criterion reference:** `docs/plan/R5.S1.md` T12 row (`R5-DEEP-A2` finding 1); precedent `artifacts/sprint-R5.S1/T9/review-c1-r3.md`
- **Review cycle / round:** `R5S1T12-C1` / 1
- **Base / target ref:** `10811f932aa950e076044b4a8338e33d5544d51deeba7ebc911bb55604c47aa4` / `main` (worktree `HEAD` agrees)
- **Verdict:** **PASS** (`advance: true`)

## Actionable findings

None.

## Criterion checks

- **(a) Both variants keep Python covered with Rust zero present, Rust row still gaps.** `python_coverage::stage_gaps` now excludes a finding stamped at the declared workflow path and requires the declared stage token when one is known (`crates/swe-app/src/python_coverage.rs:133-157`). The new `rust_zero_finding_never_gaps_the_python_stage` loops over `stage_paths = [workflow]` and `[]` asserting Python `Covered` (`crates/swe-app/src/python_coverage.rs:513-543`), and the extended `empty_stage_findings_gap_only_their_own_language` loops the same two variants asserting Python `Covered` **and** Rust `Gap` (`crates/swe-app/src/coverage/tests.rs:387-411`). Rust stamps its zero at the workflow (`crates/swe-app/src/rust_floor.rs:402-417`), so the workflow-path exclusion is the discriminator.
- **(b) True Python zero still gaps, no over-exclusion.** Python stamps its own zero at a collected stage path (`crates/swe-app/src/python_floor.rs:299-315`). Controls at `tests/test_stage.txt` assert Python `Gap` in the direct test (`python_coverage.rs:545-557`) and in the joint test, where Rust stays `Covered` (`coverage/tests.rs:413-431`).
- **(c) Mirror assessment of the Rust-axis consumer.** `coverage::rust_stage_gaps` already requires `finding.path == rust workflow` and the Rust stage token (`crates/swe-app/src/coverage.rs:419-439`). A genuine Python zero is stamped at a Python stage path, which is not the Rust workflow in a valid declaration, so no functional change is warranted. The only crossing input is a workflow-stamped zero carrying the shared stage token while the workflow is also a Python stage path; that is byte-identical to a Rust zero, so ownership follows the producers' stamp convention (workflow stamp ⇒ Rust/Java, stage-path stamp ⇒ Python), which is exactly what the Python-side fix now implements. The residual case is documented in the worker summary and is not consumable at this layer.
- **(d) Minimal, same-layer, no rule-ID/coordinator/harness change, no T9 scope.** Diff is limited to the Python consumer match, its comment, two tests, and one CHANGELOG bullet. Rule IDs (`TST-006`), coordinator/selectors, and `xtask` harness files are untouched; no T9 artifact is modified (`git status` shows only `CHANGELOG.md`, `coverage/tests.rs`, `python_coverage.rs` from this task, plus pre-existing foreign `docs/PLAN.md` and untracked plan files).
- **(e) Regression tests.** Reviewer rerun: `cargo test -p swe-app --lib -- rust_zero_finding_never_gaps_the_python_stage empty_stage_findings_gap_only_their_own_language java_zero_finding_never_gaps_the_python_stage java_zero_stage_finding_gaps_only_java unsupported_and_zero_collection_are_gaps` → **5 passed, 0 failed**. Pre-fix failure is supported by the worker's recorded red run (both new tests `FAILED` with Python row `left: Gap, right: Covered`, `python_coverage.rs:528`, `coverage/tests.rs:405`) and by inspecting the base predicate, which matched a workflow-stamped zero whenever the stage path list was empty or contained the workflow.
- **(f) Unit suite and prepared groups.** Worker history records `cargo test -p swe-app --lib` → 215 passed, 0 failed (201.63 s), `cargo fmt` check exit 0, `cargo xtask release-check java-floor` → `ok (178 checks executed and matched)` (after supplying `AW_SWE_PYTHON`; the first attempt failed 7 checks only from the missing interpreter), and `cargo xtask release-check python-floor` → `ok (126 checks executed and matched)`. These are sound for no-regression; I did not rerun the full suite or prepared groups.
- **(g) Budgets and docs.** `python_coverage.rs` 581 → 639 lines, `coverage/tests.rs` 765 → 790 lines, both ≤ 800; no file approaches the 1500 hard limit. `CHANGELOG.md` has a `[Unreleased] → Fixed` bullet in user terms beside the earlier Java-attribution bullet; `README.md` needs no change because no published command behavior changed.

## Observations (nonblocking)

- The new `CHANGELOG.md` bullet is appended after the older Java-attribution bullet, while the Unreleased `Added` entries follow newest-first. Content is correct and complete; the ordering is cosmetic (an earlier review treated append order as INFO), so it does not affect the verdict.

## Snapshot

- **Manifest:** `artifacts/sprint-R5.S1/T12/review-c1-r1.manifest.json`
- **snapshot_sha256:** `efa33d3224ab531d5c3b8835b2c14d5bdde789f17d3e632c148d459cb9939431`
- **Scope:** `CHANGELOG.md`, `crates/swe-app/src/coverage/tests.rs`, `crates/swe-app/src/python_coverage.rs` (all modified on base `10811f93`).

## Verified

- Targeted regression tests pass post-fix on the candidate snapshot (reviewer rerun, 5/5).
- Both assigned variants are asserted for Python `Covered` and, jointly, Rust `Gap`; true-Python-zero controls still gap Python.
- Base predicate inspected: it cannot distinguish a Rust workflow-stamped zero from Python's own under the two variants, which is the defect being remediated.
- Rust-axis mirror requires workflow path + Rust stage token, so the fixed Python leg does not need a matching change.
- File budgets, rule-ID stability, scope isolation, and CHANGELOG presence checked on the snapshot.

## Unverified / limits

- I did not independently rebuild the pre-fix binary; the pre-fix failure rests on the recorded red run and the inspected base predicate.
- The 215-test unit suite and the `java-floor` (178) / `python-floor` (126) prepared groups are worker-run evidence reviewed in `history://R5S1T12A1`, not rerun here.
- The empty-Python-stage-paths variant is evaluator-level only: a bound Python floor rejects an empty stage path list (`crates/swe-policy/src/python_floor.rs:439`), which the worker disclosed.
