# Evidence review: R5.S1.T11 cutover verification (cycle C1, round 2)

- **task_id:** `R5|S1|T11|1`; **dispatch:** D169 (parent ROOT); worker dispatch D168
- **review_cycle_id / round:** `R5-S1-T11-C1` / **2**
- **Reviewer:** `R5S1T11R2`, attempt `T11-C1-R2`
- **Worker:** `R5S1T11A7`, attempt `T11-a7`; artifact `artifacts/R5.S1.T11-attempt2-summary.md`
- **Criterion:** `docs/plan/R5.S1.md` T11 remediation row (findings 1, 2), the cutover boundary (freeze before final evidence; T11 verifies on the exact frozen snapshot; two independent C1/R2 reviews on the same base+snapshot; single shared operator checkpoint after both PASS), plus docs-sync and coding-conventions rules.
- **Repository / ref:** `F:/ai-ml/awesome-swe`, branch `main`. **Base / HEAD:** `35edea234ffa45a31df751a6c852c55bd1200a37f3a4d58d1c3a8ca93aa8c12b`; `HEAD` and `main` agree before and after review.
- **Candidate:** uncommitted worktree over `35edea23`; 19 paths (12 modified, 7 added) frozen by T10. No commit, push, or checkpoint by the reviewer.

## Round history

| Round | Attempt / agent | Snapshot | Outcome |
|---|---|---|---|
| C1/R1 | `T11-C1-R1` / `R5S1T11C1R1` (worker `T11-a5`) | old base `ed250fd5`, snapshot `fcdf61e4…` | PASS, consumed by checkpoint `faba1c48`; **not reused** |
| C1/R2 | `T11-C1-R2` / `R5S1T11R2` (worker `T11-a7`) | base `35edea23`, snapshot `b04b561b…` | **PASS** (this report) |

## Verdict: PASS

`advance: true`; `owner_decision_required: false`. No actionable finding remains on the frozen snapshot. This is an evidence-gate result only: it does not authorize the shared T10–T11 operator checkpoint, a commit, or a push.

## Criterion-to-evidence (assigned checks a–h)

**(a) Green `r5` aggregate.** `.tmp/t11a7-r5-green.log` / `.exit` (`exit=0`, 3362.2 s), one `cargo xtask release-check r5` invocation through `.tmp/t11a6-run.ps1` (console `t11a7-r5-green-console.log`: one repo, one `JAVA_HOME`/Maven/PATH recipe) → one binary, one preflight and shared scratch root. All 14 groups printed exactly one summary each: pilot (all cases), scope-registry 89, pilot-policy 133, protected-inputs 203, python-floor 126, edge-policy 79, change-hygiene 246, schema-description 79, rust-floor 114, seam 77, plugin-v1 115, skills-install 48, skills-content 69, java-floor 178. Final line `r5: ok (… and java-floor executed and matched)`; 0 `FAILED` lines. Native evidence: `native-{clean,format,javac,error-prone,pin}-*` all `ok` (48 native lines), including the three independent red heads at their true exits and the wrong-pin gap. Joint three-language doctor from the java group: `joint-doctor-zero-{exit,exit-code,rows,TST-006-gap}` ok with Python `DEP-001`/`TST-006`/`SUP-003`, Rust `DEP-001`/`TST-006`/`SUP-001`, and Java `DEP-001`/`TST-006`/`SUP-001` all covered.

**(b) Mismatch control.** `.tmp/t11a7-qa-r5.log` / `.exit` (`exit=1`, 2648.7 s) on the QA copy (`.tmp/t11a6-qa`, mutated copy only; deleted after the run). Exactly 7 `FAILED` checks, every one `java-floor`-prefixed (`clean-exit`, `clean-no-TST-006`, `cycle-no-TST-006`, `legacy-exit`, `suppression-no-TST-006`, `suppression-near-miss-exit`, `native-clean-exit`); `java-floor: 7 of 178 check(s) failed`; no non-`java-floor` failure. The other 13 groups each printed `ok` with counts identical to the green run. Attribution is confined to `java-floor`.

**(c) True infrastructure failure.** `.tmp/t11a6-infra-r5.log` / `.exit`: `exit=2`, `r5: infrastructure failure: pinned Java toolchain could not be resolved: missing_tool: javac … .tmp\empty-java\bin`. Independently reproduced this round with the same provisioned PATH recipe and empty `JAVA_HOME`: exit `2`, same `missing_tool: javac` attribution.

**(d) Usage errors before setup.** `.tmp/t11a6-usage-{missing,extra,bogus}.log` / `.exit`: each exit `2`, elapsed 0.4–0.8 s, only the usage error text (no preflight, build, or group output). Independently reproduced all three: exit `2` each.

**(e) `r4` replay without Java.** `.tmp/t11a7-r4-nojava.log` / `.exit` (`exit=0`, 1701.4 s) with Java/Maven PATH entries filtered, `JAVA_HOME=.tmp/empty-java`, `MAVEN_HOME` unset (console). All 13 groups printed `ok` with the same counts as `r5` minus `java-floor`; final `r4: ok (… and skills-content executed and matched)`; **0** `java-floor` mentions; 0 `FAILED`.

**(f) Receipt binding.** This review's manifests bind the frozen candidate `b04b561b…` on base `35edea23…` (current) and the activation tree for provenance (historical); they never bind `faba1c48`. The worker summary references `faba1c48` only to state the receipt is *not* bound to it (line 52); no log carries it. The 19 candidate digests matched the T10 C1/R2 manifest 19/19 in two independent captures (start and finalization of this review), and every candidate file mtime precedes the evidence runs.

**(g) No coordinator/source drift; selectors and replays preserved.** `git status --porcelain -uall` is 26 entries: the 19 candidate paths plus Main-owned bookkeeping (`docs/PLAN.md` modified; six untracked `docs/plan/R*.md`). No `crates/` path and no `xtask/src/release_check.rs` change exists against the base. `xtask/src/main.rs` differs from base only by `mod java_floor_joint_cases;`; `--help` and all three usage selectors were re-run and list the existing suites including `r5`/`java-floor`. The `r4` replay above preserves the 13 pre-Java groups.

**(h) Budgets and docs.** `wc -l`, assigned base `35edea23` → candidate:

| file | base | candidate | status |
|---|---|---|---|
| `xtask/src/java_floor.rs` | 261 | 303 | ≤800 |
| `xtask/src/java_floor_cases.rs` | 755 | 748 | ≤800, did not grow |
| `xtask/src/java_floor_joint_cases.rs` | – | 533 | new, ≤800 |
| `xtask/src/main.rs` | 171 | 172 | ≤800 |

No grandfathered file grew; `fixtures/java-floor/**` is fixture data. No phase/sprint IDs or absolute paths appear in the changed source or fixtures (grep). Docs-sync: `README.md` (java-floor section) and `CHANGELOG.md` (Unreleased, existing entry extended in place) are inside the frozen candidate and describe the user-visible behavior; the worker summary artifact exists.

## Independently run checks

- `cargo fmt --check` → exit `0`.
- `cargo check --locked --bin xtask` → exit `0`.
- `cargo xtask --help` → exit `0`; `release-check` (missing), `release-check r5 extra`, `release-check bogus` → exit `2` each.
- Infra probe (empty `JAVA_HOME`, provisioned PATH) → exit `2`, Java-toolchain attribution.
- Manifest verification from Git objects/raw bytes/JCS: T10 current manifest 19/19 → `b04b561b…`; T10 activation manifest 17/17 → `04759e85…`; this review's manifests self-verified below.

## Provenance manifests (finding-4 assessment)

| Manifest | Binds | Snapshot SHA-256 |
|---|---|---|
| `artifacts/sprint-R5.S1/T11/review-c1-r2.manifest.json` | current frozen candidate, base `35edea23`, target `main`; 19 paths (12 modified, 7 added); independently recaptured at start and finalization | `b04b561ba501404812015cc1272e1edeb5148e3e0360efcaf057880d68f5bcf1` |
| `artifacts/sprint-R5.S1/T11/review-c1-r2.activation.manifest.json` | activation tree `ed250fd5` vs base `d951bc09`; the T11/shared paths that exist in that tree (3 modified: `CHANGELOG.md`, `README.md`, `xtask/src/main.rs`); read from Git objects, not the worktree | `eaaeca736f617d94ec56da21112475b40344ad5fc0e5f679e50bc5dbcf3d0dbc` |

Finding-4: the dual binding exists and is internally consistent. The two remaining original T11 paths (`.swe/policy.toml`, `xtask/src/release_check.rs`) are **not** in the activation tree `ed250fd5`; they landed in the consumed T11 checkpoint `faba1c48`, which is an ancestor of the current base `35edea23`, and `release_check.rs` is unchanged from that base in the candidate. Operator comparison of both manifests against the tree/bytes at checkpoint time is still pending and is operator-owned; no defect in the candidate follows.

## Unverified / limits (nonblocking)

- The full green `r5` (56 min), QA aggregate (44 min) and `r4` (28 min) were not rerun; their complete logs, exit files, group counts, final lines and failure attribution were inspected instead.
- The QA copy's exact two-path mutation set cannot be re-inspected (copy deleted); the copy-only method, the 7 all-`java-floor` failures and the other 13 groups' unchanged counts are the observed evidence, and the frozen tree is untouched (19/19 digests).
- The worker's pre-run digest guard is worker-run; this review independently confirms the post-run frozen state.
- Operator dual-manifest comparison and the shared T10–T11 checkpoint remain pending.

## Result fields

- `task_id`: `R5|S1|T11|1`; reviewer `attempt_id`: `T11-C1-R2`; `agent_id`: `R5S1T11R2`
- `report_path`: `artifacts/sprint-R5.S1/T11/review-c1-r2.md`; worker artifact: `artifacts/R5.S1.T11-attempt2-summary.md`
- `verdict`: **PASS**; `review_cycle_id`: `R5-S1-T11-C1`; final `review_round`: 2; `owner_decision_required`: false
- `reviewed_snapshot`: `{manifest_path: artifacts/sprint-R5.S1/T11/review-c1-r2.manifest.json, snapshot_sha256: b04b561ba501404812015cc1272e1edeb5148e3e0360efcaf057880d68f5bcf1}`
- `actionable_findings`: none
- `verified`: (a)–(h) above
- `unverified`: nonblocking items above
- `advance`: true
