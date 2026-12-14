# Evidence review: R5.S1.T10 remediation (cycle C1, round 2)

- **task_id:** `R5|S1|T10|1`
- **dispatch_id:** D166 (parent ROOT); worker dispatch D165
- **review_cycle_id / round:** `R5S1T10-C1` / 2
- **Reviewer:** `R5S1T10R2`, attempt `T10-C1-R2`
- **Worker:** `R5S1T10A2`, attempt `T10-a2`; artifact `artifacts/R5.S1.T10-attempt2-summary.md`
- **Criterion:** `docs/plan/R5.S1.md` T10 remediation row (findings 1, 2), the fixture matrix (Native/pin, Doctor, Suite-controls rows), the cutover boundary (T10 owns prepared group/fixtures/docs; freeze before T11 evidence), plus the task-level docs-sync and coding-conventions rules.
- **Repository / ref:** `F:/ai-ml/awesome-swe`, branch `main`. **Base / HEAD:** `35edea234ffa45a31df751a6c852c55bd1200a37f3a4d58d1c3a8ca93aa8c12b` (T9 remediation checkpoint; worktree HEAD and `main` agree before and after review).
- **Candidate:** uncommitted worktree over `35edea23`, 19 T10 paths (13 modified, 6 added) frozen by the worker. No commit, no push, no checkpoint.

## Round history

| Round | Outcome | Basis |
|---|---|---|
| C1/R1 (activation) | PASS (`advance: true`) | `artifacts/sprint-R5.S1/T10/review-c1-r1.md`; consumed by the activation checkpoint `ed250fd5`, not re-counted. |
| C1/R2 (remediation) | **PASS** (`advance: true`, this report) | Findings 1–2 T10 portion and the original T10 acceptance close on this snapshot. |

The worker's summary label "remediation round 1" is not authoritative; the cycle retains its count and this is round 2.

## Verdict: PASS

No actionable finding remains for the T10 portion of findings 1–2. `advance: true`; `owner_decision_required: false`. This is an evidence-gate result only: it does not authorize a checkpoint, commit, or push. The shared T10–T11 checkpoint remains a separate operator-only assignment after both reviews PASS, and the T11 cutover receipt is T11-owned and **not** claimed here.

## Criterion-to-evidence

- **Three independent native reds inside the prepared group, each at its true child exit.** `xtask/src/java_floor_joint_cases.rs:72-273` derives every head separately from `native_base` (`head_with`), declaring a `probe` slice and `native/src` beside the Maven roots so a probe diagnostic never blocks the measured stage:
  - format drift ⇒ exit `1`, exactly one `google-java-format` at `native/src/com/example/probe/Probe.java:1` "would reformat", javac/Error Prone clean with native exit `0`;
  - plain `javac` error ⇒ exit `1`, exactly one `javac` at `Probe.java:5` "incompatible types", formatter clean;
  - Error-Prone-only ⇒ exit `1`, exactly one `DeadException` at `Probe.java:5` "Exception created but not thrown" over a `label()` method-invocation source, with `javac` completed native exit `0` and Error Prone native exit `1`.
  - Observed in the probe output `.tmp/t10-probe/out.txt:44-63` and in the suite log `.tmp/t10-probe/suite2.txt:103-150`; all assertions are `ok`.
- **Clean / pin / infra controls with attribution.** Clean probe ⇒ exit `0`, no format/javac/`DeadException`/`CFG-002` findings, all three native runs completed exit `0`, Surefire completed. Wrong formatter pin (`0.0.0`) at base ⇒ exit `2` with `CFG-002` `missing_component` at `tools/java-floor.lock:1`, the toolchain run `failed`, and no formatter pass claimed. The pre-existing missing-JDK and missing-Maven children remain expected child exit `2` (`suite2.txt:58-66`); the worker's `JAVA_HOME`-empty probe records suite preflight exit `2` (inherited evidence, not rerun).
- **One clean Git B/H with Python+Rust+Java under one policy, one real doctor report.** `write_joint_floor_base` (`xtask/src/java_floor.rs:184-216`) composes the Python and Rust floor backgrounds, then the joint `.swe/policy.toml` declaring all three floors, the Java lock/workflow/POM/sources. The clean head touches `src/a.py`, `src/sample.py`, `src/c.rs`, `ApiService.java`; `doctor --coverage` exits `0` with exactly nine covered rows: Python `DEP-001`/`TST-006`/`SUP-003` (the Python-specific rows kept and asserted by the shared helper), Rust `DEP-001`/`TST-006`/`SUP-001`, Java `DEP-001` (3 graph paths), `TST-006` (`module:.`, `profile:integration`), `SUP-001` (`ApiService.java`). `assert_joint_rows` requires at least nine rows with all nine covered.
- **Java gap negative control.** The same head plus an `@Disabled` test (Java still compiles/formats green) ⇒ doctor exit `2`, `exit_code` `2`, eight covered rows; the Java `TST-006` row is `gap` with requested `['module:.', 'profile:integration']` and gap text `declared stage collected zero test nodes: declared stage "unit" in module '.' collected zero executed tests (1 skipped)` (`.tmp/t10-probe/out.txt:22`); Java `DEP-001`/`SUP-001` and every Rust/Python row stay covered.
- **Prior Java cases kept; the "three Java rows" release assertion replaced.** The `java_floor_cases.rs` diff removes only `doctor-clean-row-count == 3`, keeps every existing Java case and row assertion, and calls the joint cases; no Java case is deleted or weakened.
- **Selector/help/argument validation.** `xtask/src/main.rs` changes by one module declaration only; the selector, help and usage paths are untouched and were verified in C1/R1.
- **Standalone and aggregate.** Inherited worker logs: `java-floor` standalone exit `0`, **178 checks executed and matched** (`suite2.txt`, 0 `FAILED`); `r5` candidate green path exit `0` with all 14 groups executed once (`r5.txt`). The `r5` run is candidate evidence only: the frozen-snapshot cutover receipt remains T11's.
- **Scope isolation.** `git status` shows no `crates/`, coordinator (`xtask/src/release_check.rs`) or T8/T9 bytes changed. The worktree also carries pre-existing Main-owned edits to `docs/PLAN.md` and untracked `docs/plan/*.md`; their diffs are roadmap/plan content, they are excluded from this candidate and from the current manifest.
- **Docs.** README (`java-floor` section) and CHANGELOG (`[Unreleased]`, existing newest-first `java-floor` entry extended in place) describe the native probe heads and the joint nine-row/zero-gap proof in user terms; opt-in, prerequisites, coverage units and trust text are unchanged and still consistent. No internal work log is added.

## Budgets (wc -l, assigned base `35edea23`)

| file | base | candidate | status |
|---|---|---|---|
| `xtask/src/java_floor.rs` | 261 | 303 | ≤800 |
| `xtask/src/java_floor_cases.rs` | 755 | 748 | ≤800 |
| `xtask/src/java_floor_joint_cases.rs` | – | 533 | ≤800 |
| `xtask/src/main.rs` | 171 | 172 | ≤800 |

No grandfathered file grew. `fixtures/java-floor/**` is fixture data and budget-exempt. No plan/sprint/task IDs or absolute paths appear in the changed source or fixtures (grep-verified); no history chronicle in the new module header.

## Independently run checks

- `cargo fmt --check` → exit 0.
- `cargo check --locked --bin xtask` → clean.
- Manifest self-verification (Git objects + raw bytes + JCS digest) → 0 mismatches for both manifests, paths sorted, digests recomputed from the written files.
- Inherited logs: `java-floor` 178/178 and `r5` 14 groups (`suite2.txt`, `r5.txt`); probe output `out.txt`. The full 178-case suite and the `r5` aggregate were not rerun.

## Provenance manifests (finding 4)

| Manifest | Binds | Snapshot SHA-256 | Verification |
|---|---|---|---|
| `artifacts/sprint-R5.S1/T10/review-c1-r2.activation.manifest.json` | activation tree `ed250fd5` vs base `d951bc09`; full T10 scope incl. shared `java_floor.rs`/`head_tree.rs` and all 10 fixtures; 17 paths (15 added, 2 modified; no renames/deletions) | `04759e8527cc0d62534065a3e338dcb565b8de50407993580ba634cf63abe286` | 0 mismatches against committed blobs; hashes match the T10 activation review and batch checkpoint record. Read from Git objects, never the worktree. |
| `artifacts/sprint-R5.S1/T10/review-c1-r2.manifest.json` | current candidate on base `35edea23`, target `main`; 19 paths (13 modified, 6 added) | `b04b561ba501404812015cc1272e1edeb5148e3e0360efcaf057880d68f5bcf1` | 0 mismatches; key hashes match the worker's ready_for_review values (e.g. `java_floor_joint_cases.rs` `b884c3c2…`, `java_floor_cases.rs` `586a6da2…`, `java_floor.rs` `6328edf1…`, `main.rs` `05ee0152…`, joint policy `6d53c398…`). Captured again before finalization: HEAD unchanged, 0 mismatches. |

Operator comparison of each manifest with its tree/bytes is still pending; no history was rewritten.

## Unverified / limits (nonblocking)

- **Mismatch-1 attribution** was not independently re-run (it needs a deliberately broken candidate); it rests on the worker's run-1 log (four named failures → suite exit `1`) and the unchanged classification code, as in C1/R1.
- **Suite-level infrastructure exit `2`** is the worker's `JAVA_HOME`-empty probe; the prepared group itself only encodes expected child `2` cases (missing JDK/Maven), not a suite-preflight failure.
- **`r5` aggregate** green is candidate evidence from the worker log; its cutover receipt on the checkpointed snapshot is T11-owned and not assessed here.
- The joint Rust rows require the Rust toolchain that invoking the suite through `cargo xtask` already provides; the README's `java-floor` prerequisite list was not changed (nonblocking).
- No checkpoint, commit, or push was made or authorized by this review.
