# 60 — Advisor memo (verbatim record)

```
task_id: ASW-R1 · attempt_id: A1 · consultation_id: C1
agent: task-advisor · necessity: accelerator
status: returned, advisory only
giữ nguyên văn; tên lệnh `swe` là bản cũ — binary hiện tại là `aw-swe`
```

**Decision:** Bind one narrow Python rule to required CI before building a general policy engine. Prove that the gate rejects a change the native tool accepts, then prove that its diagnostic lets an agent fix the change without reading raw output.

**Evidence:** Main supplied the counts of six existing checks and zero mandatory bindings. Advisor read the cited research memos, both tool research artifacts, and `check_repo.py`. It did not run a gate. Ship criteria are proposed, not measured.

## 1. Rule decisions

| Rule | Class | Decision and rationale |
|---|---|---|
| DEP-001 | code | **Opt in** for a declared graph with reliable extraction; reject newly cyclic edges and show a cycle path, rather than failing every edit to a legacy cycle. |
| DEP-002 | code | **Keep** as a repository-declared edge policy: explicit module or target selectors and allowed edges, not a universal layer ordering. |
| DEP-003 | code | **Merge into DEP-002** as explicit denies; use the same extractor, policy, and diagnostic. |
| DEP-004 | code | **Drop the default line-count gate.** File length is measurable, but splitting a file can improve the score without improving the boundary. |
| DEP-005 | code | **Keep advisory, opt in per native metric.** Compare like-for-like under a pinned tool; drop the shared thresholds and the five-metric bundle. |
| DEP-006 | skill | **Drop "unused export means private."** Review intended consumers and compatibility when changing public APIs; external consumers are not in the repository graph. |
| DEP-007 | skill | **Drop the clone gate.** Use native clone reports as review hints; merge code only when the duplicated behavior should change together. |
| TST-001 | code | **Drop source mirroring; merge discovery into TST-006.** Test collection is observable; a one-file-to-one-file map rejects legitimate behavior tests. |
| TST-002 | code | **Merge declared test import boundaries into DEP-002.** Enforce an explicit `internal` boundary, not an underscore heuristic presented as proof of a public seam. |
| TST-003 | skill | **Keep as test-review guidance.** Ask which observable failure the test catches; call counts can be correct for retry or deduplication contracts. |
| TST-004 | protocol | **Keep for regression fixes.** Record base/head revisions, the targeted command, and the expected failure and pass; a reviewer distinguishes the intended failure from setup errors or flakiness. Do not auto-revert arbitrary hunks. |
| TST-005 | skill | **Drop the API-touch gate; merge into TST-003.** Require review of a meaningful assertion, not proof that a line executed. |
| TST-006 | code | **Keep for declared stages.** Bind each required stage to its actual CI job and native selector; fail unexpected zero collection, not a reviewer's disagreement about a test label. |
| SUP-001 | code | **Keep and ship first.** Require a concrete native diagnostic ID on new suppressions in supported dialects; reject bare and wildcard forms. |
| SUP-002 | protocol | **Keep for exceptions.** Require a scoped grant with rule, target, rationale, expiry, and approval reference. Code can validate the match and date; a reviewer owns the justification. |
| SUP-003 | code | **Keep per tool and suppression form.** Use native detection when verified; report unsupported coverage explicitly rather than calling an unaudited suppression current. |
| SUP-004 | code | **Drop the cap; merge counts into suppression reporting.** Report new grants and suppressions by rule and project; a per-file ratio can be improved by adding files. |
| CFG-001 | protocol | **Keep protected review of gate inputs.** Require approval for policy-bearing changes; automate only enumerated invariants. A generic diff cannot tell whether effective coverage weakened. |
| CFG-002 | code | **Keep.** Verify that the required invocation uses the locked tool version; lockfile presence alone proves nothing. |
| SCP-001 | code | **Keep where scope is authorized independently of the candidate diff.** Compare changed paths, including both sides of renames, with that approved scope. |
| SCP-002 | code | **Drop the default commit budget.** Diff size is a review-planning signal, not a correctness contract; splitting commits makes the number easy to satisfy. |
| SCP-003 | protocol | **Drop the standalone rule; merge task intent into the SCP-001 scope record.** An area label does not establish that a change has one concern. |
| DOC-001 | protocol | **Keep only where a release process consumes the record.** Record a release-note fragment or an approved no-note disposition at PR scope; a code hunk proves neither user impact nor a need for a same-commit changelog edit. |
| DOC-002 | skill | **Drop mandatory comment tags.** Keep guidance to explain non-obvious constraints; enforce a tag only as part of a named consumer's actual input contract. |
| DOC-003 | skill | **Drop the parser gate; merge into cleanup guidance.** Remove dead commented code in review; examples and snippets can also parse as code. |
| DOC-004 | protocol | **Drop the TODO regex gate.** When a maintainer accepts a deferral, record the owner and issue in the existing tracker rather than adding a second tracking system in comments. |
| DOC-005 | code | **Keep for explicitly registered exported schemas.** Check nonempty descriptions in the emitted artifact, including nested properties; do not claim that presence proves quality. |
| HYG-001 | code | **Keep narrowly.** Detect declared workstation-specific path forms in applicable source and config; do not ban absolute paths that are part of a deployment contract. |
| HYG-002 | code | **Keep.** Use a pinned secret scanner on the candidate change; block configured high-confidence matches and redact matched values from findings. |
| HYG-003 | code | **Drop the generic phase-ID regex.** Opt in only when the workflow defines an exclusive token namespace and declares the durable paths where it is forbidden. |
| HYG-004 | code | **Keep as a tracked-path policy.** Reject additions to declared scratch and build-output paths; explicitly permit generated artifacts the repository ships. |

## 2. Replace the three classification tests

The tests in `10` §0 answer the wrong question: whether an idea looks portable, not whether a gate can enforce it.

1. "The failure exists in every language" rejects useful checks (DOC-005 is enforceable for a published schema even if another project publishes none). Applicability belongs in policy.
2. "A language-independent predicate" admits bad proxies (DOC-001 changelog presence, TST-005 API reachability: portable, deterministic, neither proves the claim in the title).
3. "Only extraction varies" hides semantic differences (Go package import vs Python `TYPE_CHECKING` import vs C++ conditional include are not interchangeable edges).

**Implementer's decision rule:**

1. **Code** if the approved contract is stated in terms of an observable artifact, the manifest names scope/verifier/required event, and fixtures show a rejection *and* a legitimate nearby case that passes. The finding must state only what the verifier observed. If the contract says "meaningful" but the verifier measures "called", it fails.
2. **Protocol** if an existing workflow names the record, its consumer, the decision the consumer makes, and when. Validate shape and references mechanically; require the disposition from the named consumer. No consumer ⇒ no required record.
3. **Skill** if it names a task trigger and guides a choice or sequence without claiming a gate verdict. Otherwise **drop it**. If a native check already proves the contract, bind it; do not rewrite it.

A rule can reuse a checker across languages **only where the same contract and fixture expectations survive the mapping**. Sharing a graph algorithm does not make two graph contracts equivalent.

## 3. CLI decisions

**What breaks first: execution scope, before parsing.** One `argv(ctx)` + Boolean `incremental` does not describe what was analyzed. Change an exported API in package A; a diagnostic appears in unchanged importer B. Running only the changed package, or discarding findings outside changed paths, turns a failure into a pass. Adapter must return **planned invocations**, each with working directory, analysis units, requested vs covered scope. Keep *what changed*, *what ran*, *where a finding appeared* separate. For package/project-level checks, report affected diagnostics outside the diff; when impact is unknown, run the declared project scope or mark the required run incomplete.

**Add remediation and decision data to `Finding`:**

- `locations[]`: primary + labeled related locations; show reverse importer, cycle edge, or config setting.
- `evidence` + `policy`: observed vs expected, effective policy source, why blocking/advisory. A finding without a source file can still point to project/target/config.
- `remediation`: concrete next action + verify command; structured edits with paths, ranges, replacement text, applicability (`safe|review`); guard against stale source. No verified edit ⇒ say so.

Track coverage in `runs[]` with required/optional, completed scope, reasons for incompleteness. **A required run skipped, timed out, or unparseable returns 2**, even if findings were collected. Completed run with policy violation returns **1**. **0** = all applicable required runs completed without a blocking finding. SARIF stays an export.

**One binary, two subcommands.** `swe check` never applies edits; its CI invocation has no permission to modify source. `swe fix` is explicit, applies only safe in-scope edits, rechecks affected scope. Two binaries would not enforce either guarantee.

**Policy in repo.** `.swe/policy.toml` (bindings, selectors, gate tiers); pin tools in the existing lock; baseline with the repo; exceptions in `.swe/exceptions.toml`. A central profile is fine as a pinned reviewable input. No mutable home-directory setting may affect a required result. Protect workflow, pin, policy, and exception inputs together.

## 4. Three risks and early signals

| Risk | Early signal |
|---|---|
| Agents satisfy the proxy rather than fix the defect | On `swe check --changed BASE --fast --json` pilot runs, record **fix / valid exception / false positive** for every blocker. One legitimate change that can pass only by worsening code or requesting a routine exception ⇒ demote that binding. |
| A green result mistaken for coverage | In the gate fixture, make a required analyzer unavailable and submit an unapproved change to gate config. Require exit **2** for the unavailable analyzer and **zero successful merges** for the unapproved policy change. |
| CLI becomes a maintenance tax | On the first pinned Ruff upgrade, record adapter fixture failures and shared-engine edits. Target **zero shared-engine edits** for a format-only change. Record warm fast-tier p95 against the **3-second** budget; cold startup separate. |

## 5. Ship order

**Day 1 — prove binding.** One Python pilot repo can make a PR check required. Pin Ruff. Bind SUP-001 for new Python `noqa` and run native `RUF100`. In the *same required job*, show bare `# noqa` leaves native lint green but makes `swe check --changed BASE --fast --json` exit **1**. Fix the underlying defect without suppression → **0**. Also cover a legitimate rule-specific suppression that passes and a missing Ruff binary → **2**. One JSON report; no registry or baseline needed.

**Week 1 — prove the report improves the repair loop.** Add one pinned typed gate, **basedpyright**, with `reportUnnecessaryTypeIgnoreComment`, `reportUnnecessaryCast`, `reportIgnoreCommentWithoutRule`. Replay the ignore/cast pattern from `00` §3 with a faithful fixture; add one verified SUP-002 exception path. Bindings in `.swe/policy.toml`, fixtures in `fixtures/<rule-id>/{red,green}/`, grants in `.swe/exceptions.toml`. Run on real pilot PRs. Record whether each finding led to substantive repair, whether the agent needed raw output, whether required runs completed. If only fixtures are available, claim **enforcement**, not improved repair on real work.

**Wait:** other languages, autofix, generalized baseline/precedence engines, multi-tool suppression replay, registry/dashboard. Add Go/TS when a second project needs a gate.

## 6. Where Main is wrong

- **"Any predicate over a finite artifact belongs in code" is wrong.** The easy part is counting. A detector for calls, comments, or paths must not be promoted as proof of behavioral coverage, useful prose, or architecture. A skill ending in `swe check` does not prove the skill's judgment.
- **"Three of four languages support stale suppression" is the wrong unit.** Ruff/type-checker support particular forms; Rust `#[expect]` rather than ordinary `#[allow]`; SpotBugs/PMD say nothing about Error Prone or javac; some absences are marked unverified. Track coverage by **tool × version × suppression form**; do not build a generic strip-and-replay audit to make a language-level statistic look complete.
- **"Build the policy engine to prove binding" reverses the order.** One required PR job, one check that catches what the native oracle misses, and one independently understandable repair prove more than a registry of unbound rules. Zero findings are not a retirement signal until you know how often the rule applied and ran.
