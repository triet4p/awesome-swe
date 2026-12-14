# R5.S1.T13 evidence review C1/R1

- task_id: `R5|S1|T13|1`
- attempt_id: `T13-C1-R1`
- agent_id: `R5S1T13R1`
- review_cycle_id: `R5S1T13-C1`; review_round: **1**
- worker: attempt `T13-a1`, agent `R5S1T13A1`, artifact `artifacts/R5.S1.T13-attempt1-summary.md`
- criterion: `docs/plan/R5.S1.md` T13 row (R5-DEEP-A3 findings 1–2)
- report_path: `artifacts/sprint-R5.S1/T13/review-c1-r1.md`
- reviewed_snapshot: `artifacts/sprint-R5.S1/T13/review-c1-r1.manifest.json`, `snapshot_sha256` `69b6f0e59f6549259eae97a3f995fb5d220f1faec3fd8ec3ac20bd73fd7c8314` (tip `6e562ce9`, branch `main`, empty source scope)
- verdict: **PASS**; advance: `true`; owner_decision_required: `false`

## Round outcomes

- **Round 1 (this report): PASS.** Evidence-only attempt on tip `6e562ce989f0922bab6281c4f10c3f3acc48a713386ed992da6828f6988df7e8`; worker evidence rechecked against its logs, and all four doctor variants were independently rerun.

## Verified

- **(a) Real-binary A proof.** `.tmp/t13/t13-A-doctor.json.log` (base `bb80db68`, head `bb4771bc`, exit 2) shows Python DEP-001/TST-006/SUP-003 `covered` and Rust TST-006 `gap` (`declared stage collected zero test nodes`). The scratch repo shares one workflow (`.github/workflows/fixture-stage.yml`, job `test`) and one stage id `unit` between both floors, with Python stage path `tests/test_stage.txt` and Rust step `cargo-test`. I reran `target/debug/aw-swe.exe doctor --coverage --changed … --head … --json` with the recorded Windows-style provisioned env and reproduced the same rows and exit 2.
- **Control C.** `.tmp/t13/t13-C-doctor.json.log` shows Python TST-006 `gap`, Rust all `covered`, exit 2; rerun reproduced it identically (true Python zero gaps only Python).
- **(b) B/A2 fail closed.** Reruns reproduced: B (`paths = []`) gaps every Python row with `invalid [python_floor]: stage paths must declare at least one path` (declaration validator); A2 (workflow path among Python stage paths) gaps Python TST-006 with `unsupported paths need candidate import` / `unsupported targets in the pytest run` (pytest scope classifier). Both are structural rejections before a covered Python leg can exist, not missing measurements. Main's recorded disposition (A real-binary proof + T12 evaluator tests; B/A2 unreachable-harmful, known-unmet-by-design, no source change) is consistent with this evidence and with the deep review's request that Main resolve the criterion/evidence boundary.
- **(c) `r5` re-bind.** `.tmp/t13/t13-r5.exit` = `exit=0`, `elapsed_seconds=2085.6`, `args=release-check r5`; `.tmp/t13/t13-r5.log` has each of the 14 groups exactly once (pilot, scope-registry 89, pilot-policy 133, protected-inputs 203, python-floor 126, edge-policy 79, change-hygiene 246, schema-description 79, rust-floor 114, seam 77, plugin-v1 115, skills-install 48, skills-content 69, java-floor 178) and the final line `r5: ok (…14 groups… executed and matched)`. One invocation, one setup (console2); the discarded first launch (exit 2, positional binding) is not receipt evidence. The run at 04:28 postdates tip commit `6e562ce9` (03:45) and HEAD/worktree are unchanged since, so it is bound to the final snapshot.
- **(d) Zero source diff.** `git status --short` shows only pre-existing foreign docs changes (` M docs/PLAN.md`, untracked `docs/plan/R3.S1.md`, `R3.S2.md`, `R4.S1.md`, `R4.S2.md`, `R4.S3.md`, `R5.S1.md`); no staged changes; `git rev-list --count 6e562ce..HEAD` = 0. `artifacts/*` and `.tmp/` are ignored.
- **(e) Budgets/docs-sync.** No changed source files, so no file-budget or line-count violation. Evidence-only task: no user-visible behavior change, so no README/CHANGELOG update is required; the summary is an ignored artifact. Binary hash `2191c8dd…bcc707a` matches `target/debug/aw-swe.exe`.

## Actionable findings

None.

## Unverified / nonblocking

- The T13 row's literal "both variants ⇒ Python covered" is not established at real-binary level; it is accepted only under Main's recorded disposition (in `artifacts/sprint-R5.S1/state/T13-a1-supervision.md` and the worker summary), not repeated in the plan row.
- The `r5` log itself carries no commit stamp; snapshot binding rests on the unchanged tip/worktree and the worker history timing. The 2085.6 s aggregate was not rerun (inherited evidence), only its log, exit, group counts and final line were verified.
