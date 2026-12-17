# agent-workflow — first-party workflow bundle

A versioned local bundle carrying the portable workflow skills authored
and committed in this repository. It is installed only through an
explicit local source; it is **not** part of the binary's embedded
default bundle, and a bare `aw-swe skills install` never installs it.

## Canonical source and one-way flow

The canonical source is the skill tree in this directory:

| Installed path (`~/.agents/skills/…`) | Canonical file in this repository |
|---|---|
| `agent-workflow/SKILL.md` | `plugins/agent-workflow/agent-workflow/SKILL.md` |
| `agent-workflow/references/roles.md` | `plugins/agent-workflow/agent-workflow/references/roles.md` |
| `agent-workflow/references/evidence-and-checkpoint.md` | `plugins/agent-workflow/agent-workflow/references/evidence-and-checkpoint.md` |
| `agent-workflow/references/omp.md` | `plugins/agent-workflow/agent-workflow/references/omp.md` |
| `aw-swe-implement-atomic-task/SKILL.md` | `plugins/agent-workflow/aw-swe-implement-atomic-task/SKILL.md` |

`bundle.json` in this directory is the only inventory: it names the
bundle version and exactly these payload files, by path relative to
this directory. There is no second Markdown copy of the payload
anywhere — the bundle points directly at the canonical files above.

Flow is strictly one way:

```
canonical tree (this directory) → bundle.json → aw-swe skills install → ~/.agents/skills/
```

Nothing installs back into the repository, and no installed copy is
ever synced back to the canonical tree. Edits are made in the
canonical tree and take effect on the next install.

## Install and status

From a checkout of this repository:

```
aw-swe skills install --source plugins/agent-workflow
aw-swe skills status
```

`--source` is explicit: a missing or malformed source is refused with
exit `2` and installs nothing — there is no fallback to the embedded
default bundle. `skills status` exits `0` when every installed file
still matches the SHA-256 digest recorded in the install marker
(`~/.agents/skills/.aw-swe-skills.json`), and `1` on edited or missing
files. The marker records the bundle version from `bundle.json`, so a
later install of a different pack into the same home replaces the
marker: a green status then describes that later pack, not this one.

## Verification

```
cargo xtask release-check workflow-bundle
```

This gate builds `aw-swe` from the checkout and, in an isolated trial
home (`HOME` and `USERPROFILE` both pinned to the trial root for the
child only), installs this bundle and compares the installed
inventory, version, and SHA-256 digests directly against the canonical
files in this directory and against the install marker. It also proves
that edited or deleted payload files make status exit `1`, that a
wrong explicit `--source` is refused with exit `2` and no default
fallback, that neighboring files in the trial home are left
byte-identical, and that installing a different pack afterwards is
detected by the canonical comparison even though `skills status` is
green for that other pack.

## What packaging does not claim

Packaging, installation, and a clean `skills status` prove only that
the installed bytes match the canonical inventory recorded in the
marker. They do **not** transfer or satisfy any receipt-verification
gate: receipt phases bind evidence to a frozen candidate and a
caller-assigned criterion set, and that binding is established by the
receipt commands themselves, never by installing this bundle.
Independent of receipt behaviour, this bundle carries no receipt
claims.

## Provenance

Every payload file in `bundle.json` is first-party content authored in
this repository and committed with it; distribution of this bundle
rests on that in-repository authorship. No payload is copied from a
published skills snapshot or from a user's home directory, and the
inventory check in the `workflow-bundle` gate fails if the bundle ever
names a file outside the two canonical skill trees
(`agent-workflow/` and `aw-swe-implement-atomic-task/`).

## Two-caller pilot recipe

The same scenario set runs through two callers: a plain
non-OMP consumer driving the built binary with JSON files and
Git (`cargo xtask release-check workflow`), and an OMP caller
using this pack installed in an isolated home. The scenario
ids, expectations, and verdicts are identical for both callers;
only the transport differs (files/CLI versus runtime dispatch).
The `workflow` gate also checks that every id below is listed
in this README, so the matrix cannot silently drift apart.

### Scenario matrix

| Id | Scenario | Expected outcome (both callers) |
|---|---|---|
| `WF-01` | Light completion recognised with no Git authority | Candidate-phase receipt verify passes on the uncommitted candidate; HEAD stays at the approved scope commit and the index is unchanged. No commit is made or needed. |
| `WF-02` | Full identity mismatch / stale attempt | A context naming another attempt, another reviewer, or another assessment is rejected (`context-mismatch` / review rejection, non-zero exit) — never silently re-bound. |
| `WF-03` | PASS reuse after candidate mutation | The bound evidence + reviewer PASS verifies once; the same records replayed against a mutated candidate fail at the review phase and at the candidate phase. |
| `WF-04` | No default Git rights | Capture and verify (candidate and review phases) leave HEAD, the symbolic ref, the index bytes, and `git status` unchanged: nothing is staged, committed, or moved by the verifier. |
| `WF-05` | Receipt shadow ↔ current manifest agree | On a valid candidate the receipt's scope-manifest digest equals the approved manifest bytes at the scope commit, and the receipt inventory equals the current-manifest record. A context bound to a different scope commit is refused. |
| `WF-06` | Drift at staging | A correct stage passes pre-checkpoint and matches the manifest from the index; restaging different bytes fails pre-checkpoint **and** disagrees with the manifest record. |
| `WF-07` | Drift after review | A post-PASS mutation fails the review replay, fails pre-checkpoint once staged, and disagrees with the manifest from both the index and the worktree. |
| `WF-08` | Isolated install, no role surface | Installing this pack into a trial home creates exactly the payload files and the install marker; neighbouring files (including any role-directory sentinel) are byte-identical. Installation proves nothing about role discovery. |

"Current manifest" names the two carriers the current flow
already produces: the approved scope manifest read at the
scope commit (whose digest the receipt binds), and the
candidate manifest record (path → status + SHA-256) frozen
per candidate. "Receipt shadow" is the `aw-swe receipt`
capture/verify output produced alongside those carriers. The
pilot claim is narrow: on a valid candidate both carriers
agree, and injected drift is blocked by both — in the non-OMP
gate from the index/worktree surfaces, in the OMP recipe from
the same surfaces via the same CLI.

### Non-OMP caller (deterministic gate)

```
cargo xtask release-check workflow
cargo xtask release-check workflow-bundle
```

The first command is the executable form of this matrix: each
case builds a throwaway repository (base commit + approved
scope commit), freezes a candidate (modify/add/delete inside
the approved scope) from a caller-supplied JSON context kept
outside the worktree, and asserts the outcomes above using
only the built `aw-swe` binary, Git, and JSON files. It uses
no runtime roles, spawns no agents, and needs no home skills
beyond the `WF-08` isolated-install case.

### OMP caller recipe (isolated home)

Prerequisites: a checkout of this repository, the built
`aw-swe` binary, and an OMP runtime in which the **caller**
has configured the named roles it intends to use. Role names
are the caller's configuration (see
[`references/omp.md`](agent-workflow/references/omp.md)); this
pack prescribes no role files and copies none.

1. **Isolated install.** Pin a trial home for the runtime
   session and install only from this checkout:

   ```
   aw-swe skills install --source plugins/agent-workflow
   aw-swe skills status
   ```

   with `HOME` and `USERPROFILE` both pointing at the trial
   root. Status `0` proves the installed bytes match the
   marker; it does not prove any role is loaded (see step 5).
   Launch the OMP session itself with the same pinned
   `HOME`/`USERPROFILE` trial root, so the runtime process —
   not only the install commands — sees only the trial home.
   The pinning applies to **every** command in this recipe:
   `skills install`, `skills status`, and every `receipt
   capture` / `receipt verify` invocation inherit the trial
   `HOME`/`USERPROFILE` for the whole session. Never run any
   of them against the live home during the pilot.

2. **Confirm role discovery from the runtime itself.** Before
   any dispatch, enumerate roles through the runtime's own
   discovery surface and record its verbatim output. In this
   runtime family that surface is the session's agent roster
   (the `agent://peers` listing) together with the role list
   offered at dispatch time; in another runtime use the
   equivalent dispatch-time enumeration and record it
   verbatim. Confirm each configured role needed below
   (worker, evidence reviewer, operator, by the caller's
   configured names) appears in that output. Expected shape
   of the enumeration output: one entry per configured role
   carrying its role kind/name and spawn state — the same
   named-role dispatch surface this sprint's own runs used
   (task dispatch by named role, asynchronous completion
   delivery matched by echoed identity; see the supervision
   records under `artifacts/sprint-R7.S1/state/` for the
   recorded shape). Never infer
   discovery from `skills status` or from the presence of
   installed skill files. If a needed role is missing, stop
   and report the gap (capability, configured role name, no
   spawn occurred). Do not fall back to another role, and do
   not copy role files from elsewhere: role configuration is
   the caller's, and copying roles without rights is out of
   scope for this pack.

3. **Light brief (WF-01, WF-04).** Hand the worker a Light
   brief with the portable identity (`work_id`, `attempt_id`),
   scope, criteria, and authority explicitly **none** for Git.
   The Light recipe contains no reviewer dispatch and no
   operator dispatch — completion without review or checkpoint
   is by construction, not by omission at runtime. Recognise
   completion only from a `completed` result whose echoed
   identity matches the brief in force. Where the assignment
   names the receipt surface, freeze and verify the candidate
   with `receipt capture` / `receipt verify --phase candidate`;
   HEAD and index must be unchanged afterwards (WF-04). The
   context file is caller-supplied JSON; the Light/candidate
   shape is:

   ```json
   {"version": "aw-swe-receipt-context-v1", "work_id": "work-1",
    "attempt_id": "attempt-1", "repo_id": "repo-test",
    "base_oid": "<base>", "target_ref": "refs/heads/main",
    "expected_head_oid": "<scope-commit>",
    "scope": {"task": "<task>", "oid": "<scope-commit>"},
    "foreign_paths": []}
   ```

4. **Full brief (WF-02, WF-03, WF-05, WF-06, WF-07).** Hand
   the worker a Full brief carrying the caller-trusted
   `repo_id`, `base_oid`, `target_ref`, the approved scope
   reference, and the expected tip. Dispatches, in order:
   the worker; then, only after the worker freezes its
   candidate and evidence, an **independent** evidence
   reviewer under a fresh assessment identity; then, only
   after a matching PASS, a **fresh** operator for the
   checkpoint. The evaluator of a candidate never executes
   its checkpoint. At each boundary apply the receipt phases
   the assignment names (`candidate`, `review`,
   `pre-checkpoint`, `post-checkpoint`) with fresh
   caller-supplied contexts, and check shadow ↔ manifest
   agreement on the valid candidate (WF-05): receipt scope
   digest equals the approved manifest bytes, receipt
   inventory equals the current-manifest record. Exercise
   drift exactly as the matrix states: restage different
   bytes after a correct stage (WF-06) and mutate after the
   reviewer PASS (WF-07); both the receipt phases and the
   manifest recomputation (from the index surface for
   staging, from the worktree surface post-review) must
   block. Replay the PASS records against a mutated candidate
   to confirm WF-03, and confirm a stale-attempt or
   wrong-reviewer context is refused (WF-02). Example
   caller-supplied contexts for the later phases — the
   candidate shape above plus, for `review`:

   ```json
   {"version": "aw-swe-receipt-context-v1", "work_id": "work-1",
    "attempt_id": "attempt-1", "repo_id": "repo-test",
    "base_oid": "<base>", "target_ref": "refs/heads/main",
    "expected_head_oid": "<scope-commit>",
    "scope": {"task": "<task>", "oid": "<scope-commit>"},
    "foreign_paths": [],
    "criteria": ["crit-1"],
    "required_evidence": [{"criterion_id": "crit-1", "check": "fixture-check"}],
    "reviewer_id": "<reviewer>", "assessment_id": "<assessment>"}
   ```

   and for `pre-checkpoint` / `post-checkpoint` additionally
   `"operator_id": "<operator>"`,
   `"expected_review_digest": "<review-digest>"`, and
   `"checkpoint_partitions": []` (post-checkpoint also names
   `"expected_tip_oid": "<tip>"` once the tip exists).
   Evidence and review records are caller-assigned JSON files
   bound by digest (see the receipt commands' own usage text);
   report bytes live under the `--artifact-root` the caller
   names.

5. **Discovery confirmation and missing-role negative
   (WF-08 companion).** Re-confirm at dispatch time — not
   from the step-1 install — that the runtime discovers the
   configured reviewer and operator roles. A clean
   `skills status` alongside undiscoverable roles is a
   reported stop, not a pass: installation and discovery are
   separate mechanisms, and only the runtime's own enumeration
   settles the second. Negative procedure, in the trial home
   only: (a) record the step-2 enumeration verbatim; (b)
   remove or rename one configured role in the caller's own
   trial configuration; (c) re-enumerate — the role must be
   absent; (d) attempt the dispatch — the caller must stop
   and report capability + configured role name + "no spawn
   occurred", with no fallback role spawned and no role file
   copied from anywhere; (e) restore the trial configuration
   and re-enumerate to confirm the role is back. Record
   (a)–(e) outputs as the WF-08 discovery evidence.

### Metrics recording (observational only)

Record, per pilot run: dispatch count (worker / reviewer /
operator spawns), meaningful supervision exchanges (transitions
the caller actually acted on: readiness accepted, PASS
recorded, checkpoint dispatched, timer invalidations),
duplicate-record count (re-assessments or replays of the same
candidate/identity), and errors caught vs. missed by each
carrier (receipt shadow, current manifest, reviewer). These
numbers are **observational only**: the pilot requires correct
behaviour on every matrix row and sets no savings, speed, or
exchange-reduction threshold. A run that records a missed
error on any row has failed the pilot regardless of counts.
