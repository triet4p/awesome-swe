---
name: tester
description: Plan test coverage by stage, run the appropriate checks, and wire language-native test and lint gates into CI.
---

# Tester

Use this skill when adding or changing behavior, diagnosing a test failure, selecting which checks to run, or setting up test CI. Follow the repository's conventions and the testing discipline restated below; this skill covers workflow, not the discipline itself. The discipline's upstream source is the `testing.md` rule in the coding-agent-stacks tree (see the bundle README provenance); it is **not** bundled here and no file outside this bundle is required to use this skill.

Testing discipline (non-binding guidance, restated in full): a meaningful test proves an observable behavior or contract and would fail for a plausible regression — never add a test that only asserts wiring, implementation/source text, incidental defaults, a function's existence, a non-throw, or that output merely grew. Treat a failing existing regression test as a sealed contract: a failure signals a behavior change and needs a recorded decision, never a silent edit, weakening, or deletion. Retire or replace stale tests in the same scope as the behavior change that made them stale. Organize tests in stages mirroring the production directory structure; keep fast, isolated tests separate from broader integration and end-to-end coverage.

## Bound predicates only (pilot rule)

This pilot skill creates no gate, finding, or verdict of its own, and it imports **no new heuristic** — in particular the upstream `check_repo.py` mechanical pre-check is not part of this bundle and must not be treated as a gate. The only predicates that may decide a result are ones already bound in the target repository's committed policy, judged by `aw-swe check` over an explicit base/head pair (prefer `--json`; keep `findings[]` and `runs[]`). In the `aw-swe` repository those bound predicates include:

- `SCP-001` / `SCP-004` — changed paths must lie inside the approved scope manifest / declared use-case seam;
- `DEP-004` — a changed file must not worsen the file-size ratchet (advisory, never blocks alone);
- `HYG-001` / `HYG-002` / `HYG-004` — no new workstation absolute paths, no bound secret-detector matches, no newly tracked denied paths;
- `TST-006` — a declared Python test stage must map to the base-named workflow job/step collecting that stage with at least one observed node.

Exit `1` from `check` means a required predicate blocked: report the findings. Exit `2` means incomplete (missing/wrong-version tool, unresolvable input): propagate it as not-measured — never drop a required run, an input, or a pin to turn `2` into a pass. Mirror layout, phase identifiers, whether a test is "meaningful", and stage choice remain non-binding judgement for a human caller; they are not findings.

## Choose coverage by stage

Add coverage at the narrowest stage that exercises the behavior's real boundary; add broader stages only when they protect a distinct consumer-visible path.

| Stage | Write when | Run when |
|---|---|---|
| Unit | A function, module, or isolated domain rule has behavior that can be checked without external services. | On each local change and every CI change-validation run. Keep this stage fast and deterministic. |
| Integration | Correctness depends on interaction across modules, persistence, a protocol, or a service boundary. | Locally when touching that boundary; in CI for changes that can affect it. Use controlled dependencies or the repository's established test environment. |
| End-to-end | A critical user journey or deployed interface needs a check that narrower tests cannot establish. | Locally for the affected journey when practical; run in CI on relevant changes or a dedicated pre-release gate. Keep the set focused. |

Keep tests in the project's established test root.

## Run checks

1. Inspect the changed production paths and relevant tests; identify the narrowest affected stage.
2. Run the focused test or test module first, then the complete unit stage. Run affected integration or end-to-end checks when their boundary or journey is touched.

3. Before proposing a change, run the repository's required test stages and language-native lint, format-check, and type-check commands. Do not replace a failing required check with a broader or unrelated check.
4. If a regression test fails, consult the testing discipline above before changing the test.

## CI workflow scaffolding

Run change-validation workflows on pull requests and pushes to the protected branch. Make fast tests and language-native quality checks required gates; add integration and end-to-end jobs for the changes or release boundaries they cover. Pin the runtime/toolchain to the repository's supported version, install from its lockfile, and use the repository's actual commands. The examples below are job-step scaffolds, not assumed project commands; retain only the applicable language and replace placeholders with configured scripts.

### Python

```yaml
- uses: actions/setup-python@v5
  with:
    python-version: "<supported-version>"
- run: <locked dependency install command>
- run: <pytest unit command>
- run: <ruff check command>
- run: <ruff format --check command>
- run: <type checker command, when configured>
```

### JavaScript or TypeScript

```yaml
- uses: actions/setup-node@v4
  with:
    node-version: "<supported-version>"
    cache: npm
- run: npm ci
- run: npm test -- --run
- run: npm run lint --if-present
- run: npm run format:check --if-present
- run: npm run typecheck --if-present
```

### Rust

```yaml
- uses: dtolnay/rust-toolchain@stable
  with:
    components: clippy, rustfmt
- run: cargo test --workspace
- run: cargo clippy --workspace --all-targets --all-features -- -D warnings
- run: cargo fmt --all -- --check
```

### Go

```yaml
- uses: actions/setup-go@v5
  with:
    go-version: "<supported-version>"
- run: go test ./...
- run: go vet ./...
- run: <configured Go linter command>
```

Language-native linters and format checks belong as executable CI gates beside the test steps, not as prose-only reminders. Keep test-stage jobs independently selectable where practical, and make the checks appropriate to the change required for merge.
