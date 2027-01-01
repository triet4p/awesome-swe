# `aw-swe` CLI reference

Command index for the `aw-swe` binary, generated from its own
`--help` output. This page answers "which command" and "what are
its exact flags and exit codes"; the guide (`docs/guide.md`) keeps the worked
examples and the trust guidance, and is not repeated here.

## Choosing a lane

Pick by intent, then read that command's exact spelling in the
generated reference below:

| Intent | Lane |
|---|---|
| Verify a change against committed policy | `check` |
| Create an approved scope manifest (commit it before relying on it) | `scope init` |
| Judge a head against an approved scope manifest | `scope check` |
| Derive a seam draft from a range (a draft, never an approval) | `scope seam derive` |
| Lint a catalog snapshot and replay its fixtures | `doctor` |
| Report metrics only; this lane never gates | `audit` |
| Preview a repository read-only without running gates or writing | `preview` |
| Vendor the rule catalog embedded in this binary into a repository | `catalog init` |
| Test a plugin locally as trusted code (not a sandbox) | `plugin test` |
| Install a skills bundle into the home directory | `skills install` |
| Report drift against the last install marker; never writes | `skills status` |
| Freeze a candidate receipt from an approved context | `receipt capture` |
| Verify a frozen receipt against its context later | `receipt verify` |

Field tables for the formats these commands read and write
(manifests, policies, reports, receipts) live in the
`aw-swe-schema` skill references -- `skills/aw-swe-schema/references/*.md`
in the checkout, installed under `~/.agents/skills/aw-swe-schema/references/`
after `aw-swe skills install` -- and are not repeated here.

## Generated reference

<!-- BEGIN GENERATED: stdout of `aw-swe --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
Usage: aw-swe <command> [options]

Commands:
  aw-swe check --changed <base> [--head <head>]
             [--scope-task <task> --scope-ref <approved-oid>]
             [--protected-inputs [--gates] [--protected-review-stdin]] [--json]
  aw-swe scope init --task <id> --base <ref> --plan <path> --section <heading>
             --allow <glob>... --forbid <glob>... [--criterion <id>...] [--uc <slug>]
  aw-swe scope check --task <id> --scope-ref <approved-oid> [--head <head>] [--json]
  aw-swe scope seam derive --uc <slug> --from <base>..<head>
  aw-swe doctor [--catalog <root>] [--previous-catalog <root>] [--counters <file>]
             [--exceptions <file> --exceptions-ref <ref>] [--coverage --changed <base> [--head <head>]] [--json]
  aw-swe audit --metrics --changed <base> [--head <head>]
             [--scope-task <task> --scope-ref <approved-oid>] [--json]
  aw-swe observer batch --root <trusted-root> < request.jsonl
  aw-swe preview --root <dir> [--base <B> --head <H>] [--json]
  aw-swe plan --root <dir> [--base <B> --head <H>] --boundary <name> [--json]
             [--execute [--runner-spec <caller-spec.json>]]
  aw-swe plugin test <dir>
  aw-swe skills install [--source <dir>]
  aw-swe skills status
  aw-swe receipt capture --context <approved-context.json> --view worktree|index|head [--head <oid>]
  aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase candidate
  aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase review
             [--evidence <file> ...] [--review <file>] [--artifact-root <dir>]
  aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase pre-checkpoint
             [--review <file>] [--artifact-root <dir>]
  aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase post-checkpoint
             [--review <file>] [--artifact-root <dir>] [--protected-report <file>]
  aw-swe catalog init [--root <dir>] [--only <id,id,...>] [--trigger <t,...>]
             [--force] [--json]
  aw-swe --help
  aw-swe --version
  aw-swe -V

check:
  Use when verifying a committed change before it lands (base..head), judging an approved scope,
  or judging protected inputs. Prerequisites: the base snapshot must carry the catalog — each
  active rule needs its rules/<ID>.toml at the base; a rule missing at the base is incomplete
  (exit 2), never silently dropped. Bindings and the Ruff pin are read at the base, never the head.
  Schema: skills/aw-swe-schema/references/check-report.md,
  skills/aw-swe-schema/references/aw-swe-lock.md, and
  skills/aw-swe-schema/references/gates-manifest.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  When the base carries aw-swe.lock, the report also carries a lock section (catalog digest and
  minimum Ruff version (>=) from the lock at the base; absent on every legacy report without a lock).
  Example: aw-swe check --changed <base> --json
  --changed <base>          Base rev; the changed set is base..head (head defaults to HEAD).
  --head <head>             Head rev to check.
  --scope-task <task>       Approved scope task id. Must be given together with --scope-ref.
  --scope-ref <oid>         Approved manifest commit OID supplied by the caller; the manifest is read at that commit, never from the
                            candidate. The resolved --changed base must match the manifest base, otherwise incomplete (exit 2).
  --protected-inputs      Judge the exact full base/head commit pair: bindings and the Ruff pin are read at the base, the checks
                            run over the head snapshot, and each changed protected input is a CFG-001 finding. Requires --head,
                            and both --changed and --head must be full commit OIDs (40 or 64 hex digits); refs and short forms are
                            rejected with exit 2. Without this flag, check behaves exactly as before. Plugins declared at the base also
                            run under their declared timeouts; see plugin test below.
  --gates                   Opt-in declared gates. Requires --protected-inputs; given alone it is a usage error (exit 2). Reads
                            gates.toml at the base commit (never head or worktree); a manifest missing at the base is incomplete
                            (exit 2). Each gate runs directly (no shell) in a clean head snapshot with a bounded time and bounded
                            captured output; only a scrubbed output digest is reported, never raw output. Gate outcomes use the
                            check exit codes: 0 every gate passed, 1 a gate failed (blocked), 2 a gate is incomplete (missing
                            binary, timeout, unclassifiable exit, or pin mismatch) and the gate is named. Without --gates no gate
                            runs and no gates section appears. Trust warning: gates run candidate-influenced code from the checked
                            change, so use --gates only on an isolated runner with no credentials and no network.
  --protected-review-stdin Read one JSON review record from stdin. Requires --protected-inputs; given alone it is a usage error. An
                            approved protected change stays visible as an advisory CFG-001 finding and never waives other findings;
                            unreadable review bytes exit 2.
  --json                    Print the report as JSON (including per-rule counters).

scope init:
  Use when creating the approved scope manifest a later check will be judged against. Creates
  .swe/scope/<task>.toml in the worktree and never overwrites an existing manifest (a repeated call exits 2). Commit the
  result to create the approved ref that later checks are judged against.
  Schema: skills/aw-swe-schema/references/scope-manifest.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe scope init --task <id> --base <ref> --plan <path> --section <heading> --allow <glob> --forbid <glob>
  --task <id>               Scope task id (one safe ASCII component).
  --base <ref>              Base rev; resolved to a full commit OID and stored.
  --plan <path>             Repository-relative plan path, read at the base.
  --section <heading>       The unique plan heading whose bytes are hashed into the manifest (plan_hash); later edits make scope stale.
  --allow <glob>...         Repeatable. Base-existence rule: each glob must match a path existing at base, unless it
                            qualifies for the literal-prefix exception — the glob has a wildcard-bearing segment and
                            its static literal prefix (the non-empty segments before the first wildcard segment) exists
                            at base as a path or directory containing at least one base path, e.g. artifacts/** when
                            artifacts exists at base, or src/*.py when src/a.rs exists at base. The literal manifest
                            path is added automatically.
  --forbid <glob>...        Repeatable, at least one required. The same base-existence and literal-prefix rules apply
                            to forbid globs; forbid wins over allow. Exact paths with no wildcard and wildcard-leading
                            globs (e.g. **/*.py, *.py) get no literal-prefix exception and must match a path existing
                            at base.

  --criterion <id>...       Repeatable, optional criterion ids stored in the manifest.
  --uc <slug>               Optional use-case slug requiring a seam predicate.

scope check:
  Use when judging a candidate head against an approved scope manifest (and its seam, when the
  manifest declares a use case). The manifest and seam are read at --scope-ref, never from the
  candidate. Standalone scope check never runs Ruff.
  Schema: skills/aw-swe-schema/references/scope-manifest.md and
  skills/aw-swe-schema/references/seam.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe scope check --task <id> --scope-ref <approved-oid> --json
  --task <id>               Scope task id whose manifest should be judged.
  --scope-ref <approved-oid> Approved manifest commit OID (see check --scope-ref).
  --head <head>             Head rev to judge (default HEAD).
  --json                    Print the report as JSON (including per-rule counters).

scope seam derive:
  Use when drafting a seam for a use case from a known diff, before an approver tightens and
  commits it. Derives a seam draft from the exact two-dot --from range into
  .swe/seams/<uc>.toml (created new, never overwritten): fewer than three
  files in a directory stay exact, three or more collapse to dir/**, and
  derived_from records the endpoint OIDs. It grants no approval: tighten
  and commit it before it can be read as an approved seam.
  Schema: skills/aw-swe-schema/references/seam.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe scope seam derive --uc <slug> --from <base>..<head>
  --uc <slug>               Use-case slug the draft seam belongs to.
  --from <base>..<head>     Exact two-dot range, e.g. main..HEAD.

doctor:
  Use when linting a rule catalog before shipping it, or after editing rules/fixtures, to catch
  catalog errors and fixture regressions locally. Lints a catalog snapshot (default: the current directory as product root, holding rules/ and fixtures/), replays every active rule's
  red/green fixtures through the same bindings as check, and reports diagnostics. The default profile judges only the default-verifier
  records and never acquires Python floor tools. The snapshot is only read, never modified.
  Prerequisites: the catalog/base snapshot must use the rules/ and fixtures/ layout — rules/<ID>.toml
  records under rules/, each rule's red/green fixture trees under fixtures/. It also verifies
  aw-swe.lock beside the catalog snapshot and reports a structured lock result (matched, mismatch,
  not_pinned, or invalid with expected/actual catalog digests): mismatch/invalid are error diagnostics
  and exit non-zero, while not_pinned is a structured note that changes no exit code.
  Schema: skills/aw-swe-schema/references/doctor-counters.md,
  skills/aw-swe-schema/references/aw-swe-lock.md,
  skills/aw-swe-schema/references/exceptions.md, and skills/aw-swe-schema/references/policy.md
  (repo paths; installed under ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe doctor --json
  --catalog <root>          Product root to lint and replay (default: current directory).
  --previous-catalog <root> Previous product root; lifecycle transitions from
                            it to the current catalog are validated.
  --counters <file>         JSON array of evaluations ({rule_id, project, rule_version, outcome}) used only as retirement evidence for
                            transitions.
  --exceptions <file>       Grant records at this snapshot-relative path (canonical: .swe/exceptions.toml), validated as data only. Must
                            be given together with --exceptions-ref; a valid grant is a grant-data-valid note and never accepts or
                            applies it.
  --exceptions-ref <ref>    Commit supplying the exceptions snapshot; resolved once
                            and read from that commit, never the worktree or HEAD.
  --json                    Print diagnostics and fixture replays as JSON.
  --coverage                Evaluate declared floor coverage over one pair
                            instead of replaying fixtures. Requires --changed.
  --changed <base>          Base rev for --coverage; bindings are read there.
  --head <head>             Head rev for --coverage (default HEAD).

audit:
  Use when you want report-only coupling/change-surface metrics over a base..head pair, without
  gating anything. Report-only metrics over the declared facts, with no finding, counter, or verdict: module coupling
  (ca = distinct outside source nodes with a direct edge in, ce = distinct outside target nodes directly
  depended on, fan_in = ca, instability I = ce/(ca+ce)) and file fan-out (distinct direct targets per
  source file, as a histogram and a top-20 ranking) from the graph bound at the base and built at the
  head, plus the change surface per use case (distinct paths the resolved base..head diff actually
  touches, both ends of a rename or copy and deletions included, partitioned by the approved seam into
  inside, denied, outside, and excluded). A metric whose facts are missing is reported as undefined with
  its reason, never as a fabricated zero: no declared boundary or an incomplete graph for coupling, and
  no declared use case, no approved seam, or an unresolved diff for change surface. Instability alone is
  undefined when ca + ce is zero. Audit never gates: metric values never decide the exit code and never
  change a check or doctor outcome, and no threshold exists.
  --metrics               Required. Present the metrics; audit has no other mode.
  --changed <base>        Base rev; boundaries and bindings are read there (head defaults to HEAD).
  --head <head>           Head rev whose graph and diff are measured.
  --scope-task <task>     Approved scope task id. Must be given together with --scope-ref.
  --scope-ref <oid>       Approved manifest and seam commit OID supplied by the caller; the use case and
                          seam are read there, never from the candidate. The resolved --changed base
                          must match the manifest base, otherwise exit 2.
  --json                    Print the metrics as JSON, with each metric marked observed or undefined.
  Schema: skills/aw-swe-schema/references/audit-report.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe audit --metrics --changed <base> --json

observer batch:
  Read a bounded JSON Lines batch from stdin and reconcile it against a fresh, read-only Git snapshot.
  The first line is a header with protocol `aw-swe-observer-batch/1`, message_type `batch`, and
  flush `true`; each following line is one validated `aw-swe-observer/1` event. EOF ends the batch.
  --root <trusted-root>  Exact caller-authorized worktree root; no parent repository is discovered.
  Output contains only filtered event and Git metadata in input order. It omits event IDs, path
  hints, extensions, and raw Git diagnostics. Identity fingerprints are comparison hints, not grants.
  No local state is written; cross-invocation history is always unknown, and waits or assignment
  completion are never inferred.
  Input is limited to 4 MiB and 128 events (each event is limited by its v1 contract).
  Output is bounded by the event cap and fixed-size metadata; diagnostics use stderr only.


preview:
  Read-only discovery preview over the exact root authorized by --root: suggested profile with
  reason, default profile in use, local profile declaration/invalid state, effective
  catalog/policy/pin sources, full rule inventory (including skipped, gap, and undetermined rows)
  with an explicit next_step per row, planned floor axes, local/base mixed packages, proposals,
  conflicts, and limits. No gate, native tool, plugin, consumer, network fetch, or write is
  performed; nothing is staged, committed, or approved. Text and JSON describe the same
  explanation. JSON uses its own versioned schema (schema/preview-v1.schema.json,
  `aw-swe-preview/1`), never the plugin, check, or observer schemas. A preview report is never a
  check pass, blocked/incomplete verdict, coverage claim, or grant.
  Example: aw-swe preview --root <dir> --base <full-base-oid> --head <full-head-oid> --json
  --root <dir>      Required existing directory to read; no parent repository is discovered.
  --base <B>        Base full commit OID (40 or 64 hex digits). Must be given together with --head;
                    refs, short forms, and an implicit base derived from head are rejected (exit 2).
  --head <H>        Head full commit OID (40 or 64 hex digits); a proposal only, never an approval.
  --json            Print the versioned preview report as one JSON object to stdout; plain text otherwise.
                    Diagnostics always go to stderr, never to stdout.


plan:
  aw-swe plan --root <dir> [--base <B> --head <H>] --boundary <name> [--json]
             [--execute [--runner-spec <caller-spec.json>]
                        [--verification-state <dir>]]
  Form a headless shadow plan over the caller-authorized --root at one
  --boundary <name> (read_only|trigger|deadline|handoff). --base and --head, when
  given, must be a complete pair of full lowercase commit OIDs (40 or 64 hex
  digits); they bind the candidate to real Git commits and never grant
  approval. Default plan consumes typed authority/selection facts only: it
  runs no verifier, tool probe, plugin, or model, and exit 0 means a plan was
  formed or read, never a code pass. JSON uses its own versioned schema
  (schema/plan-v1.schema.json, aw-swe-plan/1), separates the pre-run plan
  from an optional execution shadow, and ignores only unknown keys inside
  extensions; text and JSON carry the same meaning.
  --execute is a request only, never a grant: it requires a bound --base/--head
  pair and a caller-owned --runner-spec JSON file outside --root declaring
  aw-swe-plan-runner/1, exact boundary/base/head, an absolute runner executable
  and optional digest, explicit native/external permissions (model: false), and
  optional absolute scratch. The runner never uses candidate PATH or cwd; its
  stdout is validated as aw-swe-plan-actual/1 and reflected only as filtered
  metadata. Execution status distinguishes pass, blocked, and incomplete on
  the exact boundary with authority execution_shadow_only, never review,
  integration, or merge authority. Stop by omitting --execute; return to the
  v1 check/preview lanes without changing policy, pins, gates, or receipts.
  --verification-state <dir> is an explicit opt-in to a caller-owned local
  state directory for reuse/join of equivalent native measurements; it
  requires --execute and an explicit --runner-spec grant (never a grant
  substitute), is invalid with plan-only, and is never read or written when
  omitted. On opt-in, output uses the separate versioned
  aw-swe-plan-verification/1 report (schema/plan-verification-v1.schema.json)
  whose provenance distinguishes ran, reused, joined, and miss_gap with true
  invocation counts and the linked original run; authority remains
  execution_shadow_only. Plain --execute keeps the M3 aw-swe-plan/1 report.

catalog init:
  Use when vendoring the rule catalog embedded in this binary into a repository before running
  `aw-swe check --protected-inputs` there: a repository that has never committed rules/ cannot
  load the bindings a protected check reads at its base. Writes the selected records to
  <root>/rules/<id>.toml from the embedded catalog at this binary's version only: the worktree
  rules/ is never read as a source, no file is deleted, nothing outside <root>/rules/ and the lock
  file <root>/aw-swe.lock is written, and no commit is created. The lock (catalog digest, file
  count, minimum Ruff version) is written only when the run is conflict-free; a conflict run leaves
  any existing lock untouched (or creates none) and reports the lock as not updated. Commit the
  vendored files and any lock afterwards; a protected check reads its bindings at the base commit,
  so a base older than that commit still reports the records missing
  (exit 2) -- vendoring does not rewrite history. A subset smaller than the whole catalog is valid
  because a protected check requires a record at the base only when its check actually runs for
  the checked pair; the converse also holds: add a file of a kind whose records were not vendored
  and the check stays incomplete (exit 2) until the extra records are vendored and committed, so
  a later base carries them.
  Only the rules/*.toml records are vendored, plus the lock file. The doctor replay fixtures
  (fixtures/<id>/...) are not embedded in the binary and do not come with this command: copy them
  by hand from the upstream source repository and commit them where doctor needs them. The lock
  carries the embedded minimum Ruff version, so no hand copy of the legacy tools/ruff.lock is needed once a
  lock is committed. A file already identical to the embedded record is reported unchanged.
  Example: aw-swe catalog init --trigger git
  --root <dir>            Repository root to vendor into (default: current directory; must exist).
  --only <id,id,...>      Vendor only these record ids (comma-separated, spaces trimmed). Cannot
                          be combined with --trigger; an unknown id is a usage error naming the
                          valid ids.
  --trigger <t,t,...>     Vendor only records whose trigger includes t (comma-separated and
                          repeatable; valid values from the embedded catalog: cargo, exceptions,
                          git, python). Cannot be combined with --only; an unknown trigger is a
                          usage error naming the valid values. With neither flag, every embedded
                          record is vendored.
  --force                 Overwrite an existing file whose contents differ from the embedded
                          record. Without it a differing file is kept untouched, reported under
                          conflicts, and the command exits 1; the other selected records are
                          still written or reported unchanged.
  --json                    Print the report as JSON.
  Schema: skills/aw-swe-schema/references/catalog-report.md and
  skills/aw-swe-schema/references/aw-swe-lock.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).

plugin test:
  Use when authoring a protocol-1 plugin and you want a local verdict before committing it under
  .swe/plugins/. Runs the plugin at <dir> as trusted local code on fixture-local scenarios: each declared rule's green/red
  fixture trees from its rule record, or one empty scenario when no rule declares complete fixtures. Every
  scenario runs twice and must produce the same result; output is validated with the same host rules as the
  protected check (declared rules only, completed coverage, manifest timeout), the rule under test must not
  fire on its green tree, and any file the plugin creates, modifies, or deletes inside the fixture tree
  fails the test. This is not a sandbox: I/O outside the fixture tree is neither observed nor blocked, and
  the plugin directory itself is never modified.
  Invocation contract: cwd is the scenario tree copy (each scenario runs in a scratch copy of its
  fixture tree, never in <dir> as given); the context JSON is sent on stdin; no extra argv beyond
  the manifest `command` is added; the host injects no env vars — the environment is inherited
  except PYTHONPATH, which is removed.
  Output rules: every rule id in findings/runs must be namespaced as local/<plugin>/<rule>, and
  fixture paths declared by a rule must lie inside fixtures/<rule-id>/.
  Covered semantics: offered = changed-set ∩ manifest applies patterns (a green scenario has an
  empty changed-set by design, so offered is empty there); expected = offered ∩ the rule record's
  applies.include − applies.exclude; completed ⇒ covered = expected; skipped ⇒ covered = [] plus
  a reason. Derive covered from the ctx.files keys, as in plugins/acme-tools/template-v1/checks.py:20.
  Schema: skills/aw-swe-schema/references/plugin-manifest.md,
  skills/aw-swe-schema/references/rule-record.md, skills/aw-swe-schema/references/plugin-context.md,
  and skills/aw-swe-schema/references/plugin-result.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`); JSON schemas
  schema/context.schema.json and schema/result.schema.json; worked example plugin plugins/acme-tools.
  Example: aw-swe plugin test plugins/acme-tools

skills install:
  Use when installing or upgrading the aw-swe skills bundle in your skills home. Installs a skills bundle into ~/.agents/skills (the home directory is resolved from HOME, then
  USERPROFILE). Without --source it installs the default bundle embedded in this binary at this
  binary's version, with no source tree and no network access needed. With --source <dir> it installs
  only that explicit local directory: <dir> holds a bundle.json (version + files[]) naming a version and a list of
  relative payload paths, plus the listed payload files; every listed path must stay inside the
  bundle and inside the destination. An explicit source never falls back to the embedded default,
  and a missing or invalid explicit source fails without installing anything. The install writes the
  payload files first and then ~/.agents/skills/.aw-swe-skills.json, recording the installed bundle
  version and the SHA-256 of each installed file; a failed install writes no success marker. Files
  that are not part of the bundle are left untouched. An explicit source must be a local directory
  in this build: a URL source is refused with a diagnostic rather than fetched.
  Note: the source bundle.json (version, files[]) names the payload; the install writes the
  payload first, then the ~/.agents/skills/.aw-swe-skills.json marker (version + per-file SHA-256).
  Schema: skills/aw-swe-schema/references/skills-marker.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe skills install

receipt capture:
  Use when freezing a candidate snapshot for later review/checkpoint verification. The context
  JSON must carry the exact version `aw-swe-receipt-context-v1`. Freezes the candidate delta between the approved base in the context and one observed view: raw worktree bytes
  (--view worktree), the staged blob bytes actually in the index (--view index), or the blobs in a head tree
  (--view head, --head <oid> defaults to HEAD). Output is one versioned JSON receipt on stdout with a
  domain-separated candidate digest: in-scope inventory entries (add/modify/delete tombstones with base and
  candidate mode + SHA-256) are kept separate from out-of-scope foreign delta, which is listed distinctly and is
  never absorbed into the candidate. In the worktree view, an untracked file matching .gitignore is included only
  when the approved scope (or its forbid list) covers it; ignored out-of-scope noise is never delta. Capture is read-only: it runs no clean filters, never refreshes or writes
  the index, and moves no ref. Keep the context and receipt files outside the worktree (or ignored), or they
  appear as foreign delta themselves.
  --context <file>        Caller-supplied approved context JSON: identity, expected base/ref/tip, the approved
                          scope commit whose manifest is read (never the candidate copy), and any declared
                          foreign paths. Expected values are never taken from the receipt being produced.
  --view <view>           worktree, index, or head.
  --head <oid>            Full commit OID for --view head only.
  Schema: skills/aw-swe-schema/references/receipt-context.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe receipt capture --context <approved-context.json> --view worktree

receipt verify:
  Use when re-checking a frozen receipt: candidate match, review binding, or a checkpoint phase.
  Recaptures the receipt's view and compares it entry by entry against the frozen receipt under a fresh
  caller-supplied context, printing a JSON diagnostic. The receipt is first checked against its own digest and
  then bound field by field to the context (attempt, base, tip, scope commit and manifest digest, foreign
  allowance) before any recapture, so a stale receipt replayed into a new context is a mismatch, never a pass.
  The candidate phase stops there. The review phase additionally binds caller-required machine evidence and
  one reviewer record to the same candidate digest: every required run from the context must be present,
  each evidence report pointer must match the exact bytes under the artifact root, and the review record
  must bind the candidate digest, the caller criterion set, the exact evidence-set digest, the expected
  reviewer and assessment, and a pass disposition. Reports are verified by digest under the caller-assigned
  artifact root regardless of checkout location; no machine path enters a digest. The machine verdict and
  the reviewer disposition are reported as separate fields: machine evidence never creates a reviewer
  record, and a reviewer pass never erases a machine blocker or incomplete result. The pre-checkpoint phase
  reconciles the staged view against the frozen candidate (staged bytes/mode/path) and requires declared
  foreign staging to be preserved in the index. Preservation binds the staged foreign record frozen from the
  index at capture time, independent of the candidate capture view: a worktree-only foreign change is never
  reported as lost staging, and only staging removed or altered since capture is a preservation finding. The
  post-checkpoint phase reconciles the target ref tip, the
  linear parent chain from the base through the frozen head, each operator commit against its assigned
  partition (or the derived single commit when no partitions are declared), the cumulative tree delta
  against the candidate, and the leftover staged delta, which must be exactly the declared foreign staging.
  The verifier only observes: it never stages, commits, or moves a ref, and it certifies no operator grant.
  When the context requires a protected report, the post-checkpoint phase accepts only report bytes hashing
  to the declared digest whose base/head pair is the exact observed pair with a pass verdict; a report for
  another head, tampered bytes, or a missing head is never a pass. Verify never writes to the repository:
  ref, index, and worktree are unchanged across the call.
  --context <file>        Fresh approved context JSON (same shape as capture; the review phase also reads
                          criteria, required_evidence, reviewer_id, and assessment_id from it; the checkpoint
                          phases also read operator_id, checkpoint_partitions, expected_tip_oid,
                          expected_review_digest, protected_required, and protected_report_sha256).
  --receipt <file>        The frozen candidate receipt JSON printed by capture.
  --phase <phase>         candidate, review, pre-checkpoint, or post-checkpoint.
  --evidence <file>       Review phase only. One evidence record JSON; repeatable, one file per record.
  --review <file>         Review or checkpoint phases. The reviewer disposition record JSON. Without it the
                          review phase reports missing-review even when every machine check passed; a
                          checkpoint context that declares expected_review_digest requires it likewise.
  --artifact-root <dir>   Review or checkpoint phases. Root under which portable report pointers resolve.
  --protected-report <f>  Post-checkpoint phase only. Protected check result JSON bytes (from check
                          --changed <base> --head <tip> --protected-inputs --json) to bind by digest.
  Schema: skills/aw-swe-schema/references/receipt-context.md,
  skills/aw-swe-schema/references/receipt.md, and
  skills/aw-swe-schema/references/review-records.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase candidate

skills status:
  Use when checking whether the installed skills files still match what the last install recorded.
  Judges ~/.agents/skills against the ~/.agents/skills/.aw-swe-skills.json marker left by the last install: the marker
  version is reported and every marker-listed file is rehashed, so each path is reported matched, edited, or missing.
  Files that are not in the marker are outside the drift scope and are never judged. A missing file is distinct from
  clean, and a missing or invalid marker is never reported clean. Status never writes, reinstalls, or rewrites the
  marker, so payload bytes left newer than the marker by an interrupted install report drift for those paths.
  Note: status judges only the marker inventory left by the last install (source bundle.json
  version/files[] recorded as the ~/.agents/skills/.aw-swe-skills.json marker).
  Schema: skills/aw-swe-schema/references/skills-marker.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe skills status

Exit codes:
  check / scope check:  0 pass, 1 a required run completed with blocking findings or a failed gate, 2 incomplete (missing/bad/stale/invalid scope,
                        uncompleted required run, unreadable protected review record, incomplete gate, or usage error). An incomplete scope outranks
                        blockers (exit 2) but suppression findings and runs are still reported.
  scope init:           0 created, 2 not created (usage error, extraction or validation failure, or manifest already exists).
  scope seam derive:    0 draft created, 2 not created (usage error, unresolvable or
                        empty range, or seam file already exists).
  doctor:               0 only notes/warnings, 1 lint, fixture, transition, grant, or lock (mismatch/invalid) errors, 2 a required replay could not complete
                        or an exceptions snapshot could not be resolved/read; 2 takes precedence over 1. Usage errors (including an
                        unpaired exceptions flag) exit 2. With --coverage: 0 every declared axis covered, 1 catalog lint errors, 2 any
                        axis gap or an incomplete mandatory session; 2 takes precedence.
  audit:            0 metrics reported (observed or undefined; metric values never decide this code),
                        2 usage error or unresolvable repository, base, head, or approved scope input.
  observer batch:       0 fresh Git observation emitted (history gaps remain explicit), 2 invalid batch, oversized input,
                        unreadable input, unavailable Git snapshot, or usage error.
  preview:               0 read-only preview report emitted (never a `check` pass, verdict, coverage
                        claim, or approval); 2 usage error, missing or unreadable --root, incomplete
                        --base/--head pair, ref or short OID, unresolvable full OID pair, or output
                        formatting failure (no preview report emitted).
  plan:                  0 plan formed/read (never a code pass), or execution shadow pass on the exact
                        boundary (execution_shadow_only, never review/merge authority); 1 execution shadow
                        blocked; 2 incomplete (including --execute without a caller grant, required gap,
                        or missing execution permission) or usage error (no report emitted).
  catalog init:         0 vendored (files written or unchanged, no conflicts; aw-swe.lock written), 1 conflicts reported and left
                        untouched (a differing file without --force), 2 usage error or incomplete (unknown id or trigger,
                        missing or unwritable root, or an unreadable or unwritable destination).
  skills install:         0 installed, 2 not installed (usage error, missing/invalid explicit bundle source or
                        manifest, a bundle path escaping the source or destination, an unresolvable home
                        directory, or a write failure); a failed install writes no success marker and
                        never falls back to another source.
  skills status:          0 clean (every marker-listed file matches), 1 drifted or missing/invalid marker (the check
                        ran and the reported paths are the finding), 2 usage error or unresolvable home directory.
                        Status never modifies any file. This 1 is the status command's own code, not a suite code.
  receipt capture:        0 receipt printed, 2 incomplete (unreadable context or scope manifest, unresolvable base/ref,
                        unsupported entry or view, or usage error).
  receipt verify:         0 candidate matches (pass); for the review phase, candidate plus required
                        evidence plus reviewer disposition all bind (pass); for the checkpoint phases, the
                        staged view or the tip/chain/partition/cumulative/leftover observations all match
                        (pass), 1 mismatch (digest, context binding, bytes/mode/status drift, missing or
                        unexpected paths, undeclared or changed foreign delta, a moved HEAD or tip, a wrong
                        parent, an extra or missing commit, a partition violation, lost foreign staging,
                        a protected report for another pair or with tampered bytes, report or evidence-set
                        digest mismatch, a criterion, reviewer, assessment or candidate binding
                        mismatch, a machine blocker, or a non-pass reviewer disposition), 2 incomplete
                        (unreadable inputs, an unrecapturable view, missing required evidence, reviewer
                        record, or operator expectation, a missing checkpoint head or protected report, a
                        protected report without a declared digest, or a missing or unreadable report).
  plugin test:            0 valid, 1 the plugin failed an author check (invalid output, missing or incomplete
                        run, undeclared or duplicate rule, timeout, nondeterministic result, fixture write, or
                        green-fixture finding), 2 usage or setup failure (bad directory, manifest, rule, or
                        command, unreadable fixture, or a spawn failure).

```
<!-- END GENERATED -->

## Per-command help

### `aw-swe check --help`

<!-- BEGIN GENERATED: stdout of `aw-swe check --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
check:
  Use when verifying a committed change before it lands (base..head), judging an approved scope,
  or judging protected inputs. Prerequisites: the base snapshot must carry the catalog — each
  active rule needs its rules/<ID>.toml at the base; a rule missing at the base is incomplete
  (exit 2), never silently dropped. Bindings and the Ruff pin are read at the base, never the head.
  Schema: skills/aw-swe-schema/references/check-report.md,
  skills/aw-swe-schema/references/aw-swe-lock.md, and
  skills/aw-swe-schema/references/gates-manifest.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  When the base carries aw-swe.lock, the report also carries a lock section (catalog digest and
  minimum Ruff version (>=) from the lock at the base; absent on every legacy report without a lock).
  Example: aw-swe check --changed <base> --json
  --changed <base>          Base rev; the changed set is base..head (head defaults to HEAD).
  --head <head>             Head rev to check.
  --scope-task <task>       Approved scope task id. Must be given together with --scope-ref.
  --scope-ref <oid>         Approved manifest commit OID supplied by the caller; the manifest is read at that commit, never from the
                            candidate. The resolved --changed base must match the manifest base, otherwise incomplete (exit 2).
  --protected-inputs      Judge the exact full base/head commit pair: bindings and the Ruff pin are read at the base, the checks
                            run over the head snapshot, and each changed protected input is a CFG-001 finding. Requires --head,
                            and both --changed and --head must be full commit OIDs (40 or 64 hex digits); refs and short forms are
                            rejected with exit 2. Without this flag, check behaves exactly as before. Plugins declared at the base also
                            run under their declared timeouts; see plugin test below.
  --gates                   Opt-in declared gates. Requires --protected-inputs; given alone it is a usage error (exit 2). Reads
                            gates.toml at the base commit (never head or worktree); a manifest missing at the base is incomplete
                            (exit 2). Each gate runs directly (no shell) in a clean head snapshot with a bounded time and bounded
                            captured output; only a scrubbed output digest is reported, never raw output. Gate outcomes use the
                            check exit codes: 0 every gate passed, 1 a gate failed (blocked), 2 a gate is incomplete (missing
                            binary, timeout, unclassifiable exit, or pin mismatch) and the gate is named. Without --gates no gate
                            runs and no gates section appears. Trust warning: gates run candidate-influenced code from the checked
                            change, so use --gates only on an isolated runner with no credentials and no network.
  --protected-review-stdin Read one JSON review record from stdin. Requires --protected-inputs; given alone it is a usage error. An
                            approved protected change stays visible as an advisory CFG-001 finding and never waives other findings;
                            unreadable review bytes exit 2.
  --json                    Print the report as JSON (including per-rule counters).

Exit codes:
  check / scope check:  0 pass, 1 a required run completed with blocking findings or a failed gate, 2 incomplete (missing/bad/stale/invalid scope,
                        uncompleted required run, unreadable protected review record, incomplete gate, or usage error). An incomplete scope outranks
                        blockers (exit 2) but suppression findings and runs are still reported.

```
<!-- END GENERATED -->

### `aw-swe scope --help`

<!-- BEGIN GENERATED: stdout of `aw-swe scope --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
scope init:
  Use when creating the approved scope manifest a later check will be judged against. Creates
  .swe/scope/<task>.toml in the worktree and never overwrites an existing manifest (a repeated call exits 2). Commit the
  result to create the approved ref that later checks are judged against.
  Schema: skills/aw-swe-schema/references/scope-manifest.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe scope init --task <id> --base <ref> --plan <path> --section <heading> --allow <glob> --forbid <glob>
  --task <id>               Scope task id (one safe ASCII component).
  --base <ref>              Base rev; resolved to a full commit OID and stored.
  --plan <path>             Repository-relative plan path, read at the base.
  --section <heading>       The unique plan heading whose bytes are hashed into the manifest (plan_hash); later edits make scope stale.
  --allow <glob>...         Repeatable. Base-existence rule: each glob must match a path existing at base, unless it
                            qualifies for the literal-prefix exception — the glob has a wildcard-bearing segment and
                            its static literal prefix (the non-empty segments before the first wildcard segment) exists
                            at base as a path or directory containing at least one base path, e.g. artifacts/** when
                            artifacts exists at base, or src/*.py when src/a.rs exists at base. The literal manifest
                            path is added automatically.
  --forbid <glob>...        Repeatable, at least one required. The same base-existence and literal-prefix rules apply
                            to forbid globs; forbid wins over allow. Exact paths with no wildcard and wildcard-leading
                            globs (e.g. **/*.py, *.py) get no literal-prefix exception and must match a path existing
                            at base.

  --criterion <id>...       Repeatable, optional criterion ids stored in the manifest.
  --uc <slug>               Optional use-case slug requiring a seam predicate.

scope check:
  Use when judging a candidate head against an approved scope manifest (and its seam, when the
  manifest declares a use case). The manifest and seam are read at --scope-ref, never from the
  candidate. Standalone scope check never runs Ruff.
  Schema: skills/aw-swe-schema/references/scope-manifest.md and
  skills/aw-swe-schema/references/seam.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe scope check --task <id> --scope-ref <approved-oid> --json
  --task <id>               Scope task id whose manifest should be judged.
  --scope-ref <approved-oid> Approved manifest commit OID (see check --scope-ref).
  --head <head>             Head rev to judge (default HEAD).
  --json                    Print the report as JSON (including per-rule counters).

scope seam derive:
  Use when drafting a seam for a use case from a known diff, before an approver tightens and
  commits it. Derives a seam draft from the exact two-dot --from range into
  .swe/seams/<uc>.toml (created new, never overwritten): fewer than three
  files in a directory stay exact, three or more collapse to dir/**, and
  derived_from records the endpoint OIDs. It grants no approval: tighten
  and commit it before it can be read as an approved seam.
  Schema: skills/aw-swe-schema/references/seam.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe scope seam derive --uc <slug> --from <base>..<head>
  --uc <slug>               Use-case slug the draft seam belongs to.
  --from <base>..<head>     Exact two-dot range, e.g. main..HEAD.

Exit codes:
  scope init:           0 created, 2 not created (usage error, extraction or validation failure, or manifest already exists).
  check / scope check:  0 pass, 1 a required run completed with blocking findings or a failed gate, 2 incomplete (missing/bad/stale/invalid scope,
                        uncompleted required run, unreadable protected review record, incomplete gate, or usage error). An incomplete scope outranks
                        blockers (exit 2) but suppression findings and runs are still reported.
  scope seam derive:    0 draft created, 2 not created (usage error, unresolvable or
                        empty range, or seam file already exists).

```
<!-- END GENERATED -->

### `aw-swe scope init --help`

<!-- BEGIN GENERATED: stdout of `aw-swe scope init --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
scope init:
  Use when creating the approved scope manifest a later check will be judged against. Creates
  .swe/scope/<task>.toml in the worktree and never overwrites an existing manifest (a repeated call exits 2). Commit the
  result to create the approved ref that later checks are judged against.
  Schema: skills/aw-swe-schema/references/scope-manifest.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe scope init --task <id> --base <ref> --plan <path> --section <heading> --allow <glob> --forbid <glob>
  --task <id>               Scope task id (one safe ASCII component).
  --base <ref>              Base rev; resolved to a full commit OID and stored.
  --plan <path>             Repository-relative plan path, read at the base.
  --section <heading>       The unique plan heading whose bytes are hashed into the manifest (plan_hash); later edits make scope stale.
  --allow <glob>...         Repeatable. Base-existence rule: each glob must match a path existing at base, unless it
                            qualifies for the literal-prefix exception — the glob has a wildcard-bearing segment and
                            its static literal prefix (the non-empty segments before the first wildcard segment) exists
                            at base as a path or directory containing at least one base path, e.g. artifacts/** when
                            artifacts exists at base, or src/*.py when src/a.rs exists at base. The literal manifest
                            path is added automatically.
  --forbid <glob>...        Repeatable, at least one required. The same base-existence and literal-prefix rules apply
                            to forbid globs; forbid wins over allow. Exact paths with no wildcard and wildcard-leading
                            globs (e.g. **/*.py, *.py) get no literal-prefix exception and must match a path existing
                            at base.

  --criterion <id>...       Repeatable, optional criterion ids stored in the manifest.
  --uc <slug>               Optional use-case slug requiring a seam predicate.

Exit codes:
  scope init:           0 created, 2 not created (usage error, extraction or validation failure, or manifest already exists).

```
<!-- END GENERATED -->

### `aw-swe scope check --help`

<!-- BEGIN GENERATED: stdout of `aw-swe scope check --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
scope check:
  Use when judging a candidate head against an approved scope manifest (and its seam, when the
  manifest declares a use case). The manifest and seam are read at --scope-ref, never from the
  candidate. Standalone scope check never runs Ruff.
  Schema: skills/aw-swe-schema/references/scope-manifest.md and
  skills/aw-swe-schema/references/seam.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe scope check --task <id> --scope-ref <approved-oid> --json
  --task <id>               Scope task id whose manifest should be judged.
  --scope-ref <approved-oid> Approved manifest commit OID (see check --scope-ref).
  --head <head>             Head rev to judge (default HEAD).
  --json                    Print the report as JSON (including per-rule counters).

Exit codes:
  check / scope check:  0 pass, 1 a required run completed with blocking findings or a failed gate, 2 incomplete (missing/bad/stale/invalid scope,
                        uncompleted required run, unreadable protected review record, incomplete gate, or usage error). An incomplete scope outranks
                        blockers (exit 2) but suppression findings and runs are still reported.

```
<!-- END GENERATED -->

### `aw-swe scope seam derive --help`

<!-- BEGIN GENERATED: stdout of `aw-swe scope seam derive --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
scope seam derive:
  Use when drafting a seam for a use case from a known diff, before an approver tightens and
  commits it. Derives a seam draft from the exact two-dot --from range into
  .swe/seams/<uc>.toml (created new, never overwritten): fewer than three
  files in a directory stay exact, three or more collapse to dir/**, and
  derived_from records the endpoint OIDs. It grants no approval: tighten
  and commit it before it can be read as an approved seam.
  Schema: skills/aw-swe-schema/references/seam.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe scope seam derive --uc <slug> --from <base>..<head>
  --uc <slug>               Use-case slug the draft seam belongs to.
  --from <base>..<head>     Exact two-dot range, e.g. main..HEAD.

Exit codes:
  scope seam derive:    0 draft created, 2 not created (usage error, unresolvable or
                        empty range, or seam file already exists).

```
<!-- END GENERATED -->

### `aw-swe doctor --help`

<!-- BEGIN GENERATED: stdout of `aw-swe doctor --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
doctor:
  Use when linting a rule catalog before shipping it, or after editing rules/fixtures, to catch
  catalog errors and fixture regressions locally. Lints a catalog snapshot (default: the current directory as product root, holding rules/ and fixtures/), replays every active rule's
  red/green fixtures through the same bindings as check, and reports diagnostics. The default profile judges only the default-verifier
  records and never acquires Python floor tools. The snapshot is only read, never modified.
  Prerequisites: the catalog/base snapshot must use the rules/ and fixtures/ layout — rules/<ID>.toml
  records under rules/, each rule's red/green fixture trees under fixtures/. It also verifies
  aw-swe.lock beside the catalog snapshot and reports a structured lock result (matched, mismatch,
  not_pinned, or invalid with expected/actual catalog digests): mismatch/invalid are error diagnostics
  and exit non-zero, while not_pinned is a structured note that changes no exit code.
  Schema: skills/aw-swe-schema/references/doctor-counters.md,
  skills/aw-swe-schema/references/aw-swe-lock.md,
  skills/aw-swe-schema/references/exceptions.md, and skills/aw-swe-schema/references/policy.md
  (repo paths; installed under ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe doctor --json
  --catalog <root>          Product root to lint and replay (default: current directory).
  --previous-catalog <root> Previous product root; lifecycle transitions from
                            it to the current catalog are validated.
  --counters <file>         JSON array of evaluations ({rule_id, project, rule_version, outcome}) used only as retirement evidence for
                            transitions.
  --exceptions <file>       Grant records at this snapshot-relative path (canonical: .swe/exceptions.toml), validated as data only. Must
                            be given together with --exceptions-ref; a valid grant is a grant-data-valid note and never accepts or
                            applies it.
  --exceptions-ref <ref>    Commit supplying the exceptions snapshot; resolved once
                            and read from that commit, never the worktree or HEAD.
  --json                    Print diagnostics and fixture replays as JSON.
  --coverage                Evaluate declared floor coverage over one pair
                            instead of replaying fixtures. Requires --changed.
  --changed <base>          Base rev for --coverage; bindings are read there.
  --head <head>             Head rev for --coverage (default HEAD).

Exit codes:
  doctor:               0 only notes/warnings, 1 lint, fixture, transition, grant, or lock (mismatch/invalid) errors, 2 a required replay could not complete
                        or an exceptions snapshot could not be resolved/read; 2 takes precedence over 1. Usage errors (including an
                        unpaired exceptions flag) exit 2. With --coverage: 0 every declared axis covered, 1 catalog lint errors, 2 any
                        axis gap or an incomplete mandatory session; 2 takes precedence.

```
<!-- END GENERATED -->

### `aw-swe audit --help`

<!-- BEGIN GENERATED: stdout of `aw-swe audit --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
audit:
  Use when you want report-only coupling/change-surface metrics over a base..head pair, without
  gating anything. Report-only metrics over the declared facts, with no finding, counter, or verdict: module coupling
  (ca = distinct outside source nodes with a direct edge in, ce = distinct outside target nodes directly
  depended on, fan_in = ca, instability I = ce/(ca+ce)) and file fan-out (distinct direct targets per
  source file, as a histogram and a top-20 ranking) from the graph bound at the base and built at the
  head, plus the change surface per use case (distinct paths the resolved base..head diff actually
  touches, both ends of a rename or copy and deletions included, partitioned by the approved seam into
  inside, denied, outside, and excluded). A metric whose facts are missing is reported as undefined with
  its reason, never as a fabricated zero: no declared boundary or an incomplete graph for coupling, and
  no declared use case, no approved seam, or an unresolved diff for change surface. Instability alone is
  undefined when ca + ce is zero. Audit never gates: metric values never decide the exit code and never
  change a check or doctor outcome, and no threshold exists.
  --metrics               Required. Present the metrics; audit has no other mode.
  --changed <base>        Base rev; boundaries and bindings are read there (head defaults to HEAD).
  --head <head>           Head rev whose graph and diff are measured.
  --scope-task <task>     Approved scope task id. Must be given together with --scope-ref.
  --scope-ref <oid>       Approved manifest and seam commit OID supplied by the caller; the use case and
                          seam are read there, never from the candidate. The resolved --changed base
                          must match the manifest base, otherwise exit 2.
  --json                    Print the metrics as JSON, with each metric marked observed or undefined.
  Schema: skills/aw-swe-schema/references/audit-report.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe audit --metrics --changed <base> --json

Exit codes:
  audit:            0 metrics reported (observed or undefined; metric values never decide this code),
                        2 usage error or unresolvable repository, base, head, or approved scope input.

```
<!-- END GENERATED -->

### `aw-swe preview --help`

<!-- BEGIN GENERATED: stdout of `aw-swe preview --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
preview:
  Read-only discovery preview over the exact root authorized by --root: suggested profile with
  reason, default profile in use, local profile declaration/invalid state, effective
  catalog/policy/pin sources, full rule inventory (including skipped, gap, and undetermined rows)
  with an explicit next_step per row, planned floor axes, local/base mixed packages, proposals,
  conflicts, and limits. No gate, native tool, plugin, consumer, network fetch, or write is
  performed; nothing is staged, committed, or approved. Text and JSON describe the same
  explanation. JSON uses its own versioned schema (schema/preview-v1.schema.json,
  `aw-swe-preview/1`), never the plugin, check, or observer schemas. A preview report is never a
  check pass, blocked/incomplete verdict, coverage claim, or grant.
  Example: aw-swe preview --root <dir> --base <full-base-oid> --head <full-head-oid> --json
  --root <dir>      Required existing directory to read; no parent repository is discovered.
  --base <B>        Base full commit OID (40 or 64 hex digits). Must be given together with --head;
                    refs, short forms, and an implicit base derived from head are rejected (exit 2).
  --head <H>        Head full commit OID (40 or 64 hex digits); a proposal only, never an approval.
  --json            Print the versioned preview report as one JSON object to stdout; plain text otherwise.
                    Diagnostics always go to stderr, never to stdout.


Exit codes:
  preview:               0 read-only preview report emitted (never a `check` pass, verdict, coverage
                        claim, or approval); 2 usage error, missing or unreadable --root, incomplete
                        --base/--head pair, ref or short OID, unresolvable full OID pair, or output
                        formatting failure (no preview report emitted).

```
<!-- END GENERATED -->

### `aw-swe plan --help`

<!-- BEGIN GENERATED: stdout of `aw-swe plan --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
plan:
  aw-swe plan --root <dir> [--base <B> --head <H>] --boundary <name> [--json]
             [--execute [--runner-spec <caller-spec.json>]
                        [--verification-state <dir>]]
  Form a headless shadow plan over the caller-authorized --root at one
  --boundary <name> (read_only|trigger|deadline|handoff). --base and --head, when
  given, must be a complete pair of full lowercase commit OIDs (40 or 64 hex
  digits); they bind the candidate to real Git commits and never grant
  approval. Default plan consumes typed authority/selection facts only: it
  runs no verifier, tool probe, plugin, or model, and exit 0 means a plan was
  formed or read, never a code pass. JSON uses its own versioned schema
  (schema/plan-v1.schema.json, aw-swe-plan/1), separates the pre-run plan
  from an optional execution shadow, and ignores only unknown keys inside
  extensions; text and JSON carry the same meaning.
  --execute is a request only, never a grant: it requires a bound --base/--head
  pair and a caller-owned --runner-spec JSON file outside --root declaring
  aw-swe-plan-runner/1, exact boundary/base/head, an absolute runner executable
  and optional digest, explicit native/external permissions (model: false), and
  optional absolute scratch. The runner never uses candidate PATH or cwd; its
  stdout is validated as aw-swe-plan-actual/1 and reflected only as filtered
  metadata. Execution status distinguishes pass, blocked, and incomplete on
  the exact boundary with authority execution_shadow_only, never review,
  integration, or merge authority. Stop by omitting --execute; return to the
  v1 check/preview lanes without changing policy, pins, gates, or receipts.
  --verification-state <dir> is an explicit opt-in to a caller-owned local
  state directory for reuse/join of equivalent native measurements; it
  requires --execute and an explicit --runner-spec grant (never a grant
  substitute), is invalid with plan-only, and is never read or written when
  omitted. On opt-in, output uses the separate versioned
  aw-swe-plan-verification/1 report (schema/plan-verification-v1.schema.json)
  whose provenance distinguishes ran, reused, joined, and miss_gap with true
  invocation counts and the linked original run; authority remains
  execution_shadow_only. Plain --execute keeps the M3 aw-swe-plan/1 report.

Exit codes:
  plan:                  0 plan formed/read (never a code pass), or execution shadow pass on the exact
                        boundary (execution_shadow_only, never review/merge authority); 1 execution shadow
                        blocked; 2 incomplete (including --execute without a caller grant, required gap,
                        or missing execution permission) or usage error (no report emitted).

```
<!-- END GENERATED -->

### `aw-swe catalog --help`

<!-- BEGIN GENERATED: stdout of `aw-swe catalog --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
catalog init:
  Use when vendoring the rule catalog embedded in this binary into a repository before running
  `aw-swe check --protected-inputs` there: a repository that has never committed rules/ cannot
  load the bindings a protected check reads at its base. Writes the selected records to
  <root>/rules/<id>.toml from the embedded catalog at this binary's version only: the worktree
  rules/ is never read as a source, no file is deleted, nothing outside <root>/rules/ and the lock
  file <root>/aw-swe.lock is written, and no commit is created. The lock (catalog digest, file
  count, minimum Ruff version) is written only when the run is conflict-free; a conflict run leaves
  any existing lock untouched (or creates none) and reports the lock as not updated. Commit the
  vendored files and any lock afterwards; a protected check reads its bindings at the base commit,
  so a base older than that commit still reports the records missing
  (exit 2) -- vendoring does not rewrite history. A subset smaller than the whole catalog is valid
  because a protected check requires a record at the base only when its check actually runs for
  the checked pair; the converse also holds: add a file of a kind whose records were not vendored
  and the check stays incomplete (exit 2) until the extra records are vendored and committed, so
  a later base carries them.
  Only the rules/*.toml records are vendored, plus the lock file. The doctor replay fixtures
  (fixtures/<id>/...) are not embedded in the binary and do not come with this command: copy them
  by hand from the upstream source repository and commit them where doctor needs them. The lock
  carries the embedded minimum Ruff version, so no hand copy of the legacy tools/ruff.lock is needed once a
  lock is committed. A file already identical to the embedded record is reported unchanged.
  Example: aw-swe catalog init --trigger git
  --root <dir>            Repository root to vendor into (default: current directory; must exist).
  --only <id,id,...>      Vendor only these record ids (comma-separated, spaces trimmed). Cannot
                          be combined with --trigger; an unknown id is a usage error naming the
                          valid ids.
  --trigger <t,t,...>     Vendor only records whose trigger includes t (comma-separated and
                          repeatable; valid values from the embedded catalog: cargo, exceptions,
                          git, python). Cannot be combined with --only; an unknown trigger is a
                          usage error naming the valid values. With neither flag, every embedded
                          record is vendored.
  --force                 Overwrite an existing file whose contents differ from the embedded
                          record. Without it a differing file is kept untouched, reported under
                          conflicts, and the command exits 1; the other selected records are
                          still written or reported unchanged.
  --json                    Print the report as JSON.
  Schema: skills/aw-swe-schema/references/catalog-report.md and
  skills/aw-swe-schema/references/aw-swe-lock.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).

Exit codes:
  catalog init:         0 vendored (files written or unchanged, no conflicts; aw-swe.lock written), 1 conflicts reported and left
                        untouched (a differing file without --force), 2 usage error or incomplete (unknown id or trigger,
                        missing or unwritable root, or an unreadable or unwritable destination).

```
<!-- END GENERATED -->

### `aw-swe catalog init --help`

<!-- BEGIN GENERATED: stdout of `aw-swe catalog init --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
catalog init:
  Use when vendoring the rule catalog embedded in this binary into a repository before running
  `aw-swe check --protected-inputs` there: a repository that has never committed rules/ cannot
  load the bindings a protected check reads at its base. Writes the selected records to
  <root>/rules/<id>.toml from the embedded catalog at this binary's version only: the worktree
  rules/ is never read as a source, no file is deleted, nothing outside <root>/rules/ and the lock
  file <root>/aw-swe.lock is written, and no commit is created. The lock (catalog digest, file
  count, minimum Ruff version) is written only when the run is conflict-free; a conflict run leaves
  any existing lock untouched (or creates none) and reports the lock as not updated. Commit the
  vendored files and any lock afterwards; a protected check reads its bindings at the base commit,
  so a base older than that commit still reports the records missing
  (exit 2) -- vendoring does not rewrite history. A subset smaller than the whole catalog is valid
  because a protected check requires a record at the base only when its check actually runs for
  the checked pair; the converse also holds: add a file of a kind whose records were not vendored
  and the check stays incomplete (exit 2) until the extra records are vendored and committed, so
  a later base carries them.
  Only the rules/*.toml records are vendored, plus the lock file. The doctor replay fixtures
  (fixtures/<id>/...) are not embedded in the binary and do not come with this command: copy them
  by hand from the upstream source repository and commit them where doctor needs them. The lock
  carries the embedded minimum Ruff version, so no hand copy of the legacy tools/ruff.lock is needed once a
  lock is committed. A file already identical to the embedded record is reported unchanged.
  Example: aw-swe catalog init --trigger git
  --root <dir>            Repository root to vendor into (default: current directory; must exist).
  --only <id,id,...>      Vendor only these record ids (comma-separated, spaces trimmed). Cannot
                          be combined with --trigger; an unknown id is a usage error naming the
                          valid ids.
  --trigger <t,t,...>     Vendor only records whose trigger includes t (comma-separated and
                          repeatable; valid values from the embedded catalog: cargo, exceptions,
                          git, python). Cannot be combined with --only; an unknown trigger is a
                          usage error naming the valid values. With neither flag, every embedded
                          record is vendored.
  --force                 Overwrite an existing file whose contents differ from the embedded
                          record. Without it a differing file is kept untouched, reported under
                          conflicts, and the command exits 1; the other selected records are
                          still written or reported unchanged.
  --json                    Print the report as JSON.
  Schema: skills/aw-swe-schema/references/catalog-report.md and
  skills/aw-swe-schema/references/aw-swe-lock.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).

Exit codes:
  catalog init:         0 vendored (files written or unchanged, no conflicts; aw-swe.lock written), 1 conflicts reported and left
                        untouched (a differing file without --force), 2 usage error or incomplete (unknown id or trigger,
                        missing or unwritable root, or an unreadable or unwritable destination).

```
<!-- END GENERATED -->

### `aw-swe plugin --help`

<!-- BEGIN GENERATED: stdout of `aw-swe plugin --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
plugin test:
  Use when authoring a protocol-1 plugin and you want a local verdict before committing it under
  .swe/plugins/. Runs the plugin at <dir> as trusted local code on fixture-local scenarios: each declared rule's green/red
  fixture trees from its rule record, or one empty scenario when no rule declares complete fixtures. Every
  scenario runs twice and must produce the same result; output is validated with the same host rules as the
  protected check (declared rules only, completed coverage, manifest timeout), the rule under test must not
  fire on its green tree, and any file the plugin creates, modifies, or deletes inside the fixture tree
  fails the test. This is not a sandbox: I/O outside the fixture tree is neither observed nor blocked, and
  the plugin directory itself is never modified.
  Invocation contract: cwd is the scenario tree copy (each scenario runs in a scratch copy of its
  fixture tree, never in <dir> as given); the context JSON is sent on stdin; no extra argv beyond
  the manifest `command` is added; the host injects no env vars — the environment is inherited
  except PYTHONPATH, which is removed.
  Output rules: every rule id in findings/runs must be namespaced as local/<plugin>/<rule>, and
  fixture paths declared by a rule must lie inside fixtures/<rule-id>/.
  Covered semantics: offered = changed-set ∩ manifest applies patterns (a green scenario has an
  empty changed-set by design, so offered is empty there); expected = offered ∩ the rule record's
  applies.include − applies.exclude; completed ⇒ covered = expected; skipped ⇒ covered = [] plus
  a reason. Derive covered from the ctx.files keys, as in plugins/acme-tools/template-v1/checks.py:20.
  Schema: skills/aw-swe-schema/references/plugin-manifest.md,
  skills/aw-swe-schema/references/rule-record.md, skills/aw-swe-schema/references/plugin-context.md,
  and skills/aw-swe-schema/references/plugin-result.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`); JSON schemas
  schema/context.schema.json and schema/result.schema.json; worked example plugin plugins/acme-tools.
  Example: aw-swe plugin test plugins/acme-tools

Exit codes:
  plugin test:            0 valid, 1 the plugin failed an author check (invalid output, missing or incomplete
                        run, undeclared or duplicate rule, timeout, nondeterministic result, fixture write, or
                        green-fixture finding), 2 usage or setup failure (bad directory, manifest, rule, or
                        command, unreadable fixture, or a spawn failure).

```
<!-- END GENERATED -->

### `aw-swe plugin test --help`

<!-- BEGIN GENERATED: stdout of `aw-swe plugin test --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
plugin test:
  Use when authoring a protocol-1 plugin and you want a local verdict before committing it under
  .swe/plugins/. Runs the plugin at <dir> as trusted local code on fixture-local scenarios: each declared rule's green/red
  fixture trees from its rule record, or one empty scenario when no rule declares complete fixtures. Every
  scenario runs twice and must produce the same result; output is validated with the same host rules as the
  protected check (declared rules only, completed coverage, manifest timeout), the rule under test must not
  fire on its green tree, and any file the plugin creates, modifies, or deletes inside the fixture tree
  fails the test. This is not a sandbox: I/O outside the fixture tree is neither observed nor blocked, and
  the plugin directory itself is never modified.
  Invocation contract: cwd is the scenario tree copy (each scenario runs in a scratch copy of its
  fixture tree, never in <dir> as given); the context JSON is sent on stdin; no extra argv beyond
  the manifest `command` is added; the host injects no env vars — the environment is inherited
  except PYTHONPATH, which is removed.
  Output rules: every rule id in findings/runs must be namespaced as local/<plugin>/<rule>, and
  fixture paths declared by a rule must lie inside fixtures/<rule-id>/.
  Covered semantics: offered = changed-set ∩ manifest applies patterns (a green scenario has an
  empty changed-set by design, so offered is empty there); expected = offered ∩ the rule record's
  applies.include − applies.exclude; completed ⇒ covered = expected; skipped ⇒ covered = [] plus
  a reason. Derive covered from the ctx.files keys, as in plugins/acme-tools/template-v1/checks.py:20.
  Schema: skills/aw-swe-schema/references/plugin-manifest.md,
  skills/aw-swe-schema/references/rule-record.md, skills/aw-swe-schema/references/plugin-context.md,
  and skills/aw-swe-schema/references/plugin-result.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`); JSON schemas
  schema/context.schema.json and schema/result.schema.json; worked example plugin plugins/acme-tools.
  Example: aw-swe plugin test plugins/acme-tools

Exit codes:
  plugin test:            0 valid, 1 the plugin failed an author check (invalid output, missing or incomplete
                        run, undeclared or duplicate rule, timeout, nondeterministic result, fixture write, or
                        green-fixture finding), 2 usage or setup failure (bad directory, manifest, rule, or
                        command, unreadable fixture, or a spawn failure).

```
<!-- END GENERATED -->

### `aw-swe skills --help`

<!-- BEGIN GENERATED: stdout of `aw-swe skills --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
skills install:
  Use when installing or upgrading the aw-swe skills bundle in your skills home. Installs a skills bundle into ~/.agents/skills (the home directory is resolved from HOME, then
  USERPROFILE). Without --source it installs the default bundle embedded in this binary at this
  binary's version, with no source tree and no network access needed. With --source <dir> it installs
  only that explicit local directory: <dir> holds a bundle.json (version + files[]) naming a version and a list of
  relative payload paths, plus the listed payload files; every listed path must stay inside the
  bundle and inside the destination. An explicit source never falls back to the embedded default,
  and a missing or invalid explicit source fails without installing anything. The install writes the
  payload files first and then ~/.agents/skills/.aw-swe-skills.json, recording the installed bundle
  version and the SHA-256 of each installed file; a failed install writes no success marker. Files
  that are not part of the bundle are left untouched. An explicit source must be a local directory
  in this build: a URL source is refused with a diagnostic rather than fetched.
  Note: the source bundle.json (version, files[]) names the payload; the install writes the
  payload first, then the ~/.agents/skills/.aw-swe-skills.json marker (version + per-file SHA-256).
  Schema: skills/aw-swe-schema/references/skills-marker.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe skills install

skills status:
  Use when checking whether the installed skills files still match what the last install recorded.
  Judges ~/.agents/skills against the ~/.agents/skills/.aw-swe-skills.json marker left by the last install: the marker
  version is reported and every marker-listed file is rehashed, so each path is reported matched, edited, or missing.
  Files that are not in the marker are outside the drift scope and are never judged. A missing file is distinct from
  clean, and a missing or invalid marker is never reported clean. Status never writes, reinstalls, or rewrites the
  marker, so payload bytes left newer than the marker by an interrupted install report drift for those paths.
  Note: status judges only the marker inventory left by the last install (source bundle.json
  version/files[] recorded as the ~/.agents/skills/.aw-swe-skills.json marker).
  Schema: skills/aw-swe-schema/references/skills-marker.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe skills status

Exit codes:
  skills install:         0 installed, 2 not installed (usage error, missing/invalid explicit bundle source or
                        manifest, a bundle path escaping the source or destination, an unresolvable home
                        directory, or a write failure); a failed install writes no success marker and
                        never falls back to another source.
  skills status:          0 clean (every marker-listed file matches), 1 drifted or missing/invalid marker (the check
                        ran and the reported paths are the finding), 2 usage error or unresolvable home directory.
                        Status never modifies any file. This 1 is the status command's own code, not a suite code.

```
<!-- END GENERATED -->

### `aw-swe skills install --help`

<!-- BEGIN GENERATED: stdout of `aw-swe skills install --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
skills install:
  Use when installing or upgrading the aw-swe skills bundle in your skills home. Installs a skills bundle into ~/.agents/skills (the home directory is resolved from HOME, then
  USERPROFILE). Without --source it installs the default bundle embedded in this binary at this
  binary's version, with no source tree and no network access needed. With --source <dir> it installs
  only that explicit local directory: <dir> holds a bundle.json (version + files[]) naming a version and a list of
  relative payload paths, plus the listed payload files; every listed path must stay inside the
  bundle and inside the destination. An explicit source never falls back to the embedded default,
  and a missing or invalid explicit source fails without installing anything. The install writes the
  payload files first and then ~/.agents/skills/.aw-swe-skills.json, recording the installed bundle
  version and the SHA-256 of each installed file; a failed install writes no success marker. Files
  that are not part of the bundle are left untouched. An explicit source must be a local directory
  in this build: a URL source is refused with a diagnostic rather than fetched.
  Note: the source bundle.json (version, files[]) names the payload; the install writes the
  payload first, then the ~/.agents/skills/.aw-swe-skills.json marker (version + per-file SHA-256).
  Schema: skills/aw-swe-schema/references/skills-marker.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe skills install

Exit codes:
  skills install:         0 installed, 2 not installed (usage error, missing/invalid explicit bundle source or
                        manifest, a bundle path escaping the source or destination, an unresolvable home
                        directory, or a write failure); a failed install writes no success marker and
                        never falls back to another source.

```
<!-- END GENERATED -->

### `aw-swe skills status --help`

<!-- BEGIN GENERATED: stdout of `aw-swe skills status --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
skills status:
  Use when checking whether the installed skills files still match what the last install recorded.
  Judges ~/.agents/skills against the ~/.agents/skills/.aw-swe-skills.json marker left by the last install: the marker
  version is reported and every marker-listed file is rehashed, so each path is reported matched, edited, or missing.
  Files that are not in the marker are outside the drift scope and are never judged. A missing file is distinct from
  clean, and a missing or invalid marker is never reported clean. Status never writes, reinstalls, or rewrites the
  marker, so payload bytes left newer than the marker by an interrupted install report drift for those paths.
  Note: status judges only the marker inventory left by the last install (source bundle.json
  version/files[] recorded as the ~/.agents/skills/.aw-swe-skills.json marker).
  Schema: skills/aw-swe-schema/references/skills-marker.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe skills status

Exit codes:
  skills status:          0 clean (every marker-listed file matches), 1 drifted or missing/invalid marker (the check
                        ran and the reported paths are the finding), 2 usage error or unresolvable home directory.
                        Status never modifies any file. This 1 is the status command's own code, not a suite code.

```
<!-- END GENERATED -->

### `aw-swe receipt --help`

<!-- BEGIN GENERATED: stdout of `aw-swe receipt --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
receipt capture:
  Use when freezing a candidate snapshot for later review/checkpoint verification. The context
  JSON must carry the exact version `aw-swe-receipt-context-v1`. Freezes the candidate delta between the approved base in the context and one observed view: raw worktree bytes
  (--view worktree), the staged blob bytes actually in the index (--view index), or the blobs in a head tree
  (--view head, --head <oid> defaults to HEAD). Output is one versioned JSON receipt on stdout with a
  domain-separated candidate digest: in-scope inventory entries (add/modify/delete tombstones with base and
  candidate mode + SHA-256) are kept separate from out-of-scope foreign delta, which is listed distinctly and is
  never absorbed into the candidate. In the worktree view, an untracked file matching .gitignore is included only
  when the approved scope (or its forbid list) covers it; ignored out-of-scope noise is never delta. Capture is read-only: it runs no clean filters, never refreshes or writes
  the index, and moves no ref. Keep the context and receipt files outside the worktree (or ignored), or they
  appear as foreign delta themselves.
  --context <file>        Caller-supplied approved context JSON: identity, expected base/ref/tip, the approved
                          scope commit whose manifest is read (never the candidate copy), and any declared
                          foreign paths. Expected values are never taken from the receipt being produced.
  --view <view>           worktree, index, or head.
  --head <oid>            Full commit OID for --view head only.
  Schema: skills/aw-swe-schema/references/receipt-context.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe receipt capture --context <approved-context.json> --view worktree

receipt verify:
  Use when re-checking a frozen receipt: candidate match, review binding, or a checkpoint phase.
  Recaptures the receipt's view and compares it entry by entry against the frozen receipt under a fresh
  caller-supplied context, printing a JSON diagnostic. The receipt is first checked against its own digest and
  then bound field by field to the context (attempt, base, tip, scope commit and manifest digest, foreign
  allowance) before any recapture, so a stale receipt replayed into a new context is a mismatch, never a pass.
  The candidate phase stops there. The review phase additionally binds caller-required machine evidence and
  one reviewer record to the same candidate digest: every required run from the context must be present,
  each evidence report pointer must match the exact bytes under the artifact root, and the review record
  must bind the candidate digest, the caller criterion set, the exact evidence-set digest, the expected
  reviewer and assessment, and a pass disposition. Reports are verified by digest under the caller-assigned
  artifact root regardless of checkout location; no machine path enters a digest. The machine verdict and
  the reviewer disposition are reported as separate fields: machine evidence never creates a reviewer
  record, and a reviewer pass never erases a machine blocker or incomplete result. The pre-checkpoint phase
  reconciles the staged view against the frozen candidate (staged bytes/mode/path) and requires declared
  foreign staging to be preserved in the index. Preservation binds the staged foreign record frozen from the
  index at capture time, independent of the candidate capture view: a worktree-only foreign change is never
  reported as lost staging, and only staging removed or altered since capture is a preservation finding. The
  post-checkpoint phase reconciles the target ref tip, the
  linear parent chain from the base through the frozen head, each operator commit against its assigned
  partition (or the derived single commit when no partitions are declared), the cumulative tree delta
  against the candidate, and the leftover staged delta, which must be exactly the declared foreign staging.
  The verifier only observes: it never stages, commits, or moves a ref, and it certifies no operator grant.
  When the context requires a protected report, the post-checkpoint phase accepts only report bytes hashing
  to the declared digest whose base/head pair is the exact observed pair with a pass verdict; a report for
  another head, tampered bytes, or a missing head is never a pass. Verify never writes to the repository:
  ref, index, and worktree are unchanged across the call.
  --context <file>        Fresh approved context JSON (same shape as capture; the review phase also reads
                          criteria, required_evidence, reviewer_id, and assessment_id from it; the checkpoint
                          phases also read operator_id, checkpoint_partitions, expected_tip_oid,
                          expected_review_digest, protected_required, and protected_report_sha256).
  --receipt <file>        The frozen candidate receipt JSON printed by capture.
  --phase <phase>         candidate, review, pre-checkpoint, or post-checkpoint.
  --evidence <file>       Review phase only. One evidence record JSON; repeatable, one file per record.
  --review <file>         Review or checkpoint phases. The reviewer disposition record JSON. Without it the
                          review phase reports missing-review even when every machine check passed; a
                          checkpoint context that declares expected_review_digest requires it likewise.
  --artifact-root <dir>   Review or checkpoint phases. Root under which portable report pointers resolve.
  --protected-report <f>  Post-checkpoint phase only. Protected check result JSON bytes (from check
                          --changed <base> --head <tip> --protected-inputs --json) to bind by digest.
  Schema: skills/aw-swe-schema/references/receipt-context.md,
  skills/aw-swe-schema/references/receipt.md, and
  skills/aw-swe-schema/references/review-records.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase candidate

Exit codes:
  receipt capture:        0 receipt printed, 2 incomplete (unreadable context or scope manifest, unresolvable base/ref,
                        unsupported entry or view, or usage error).
  receipt verify:         0 candidate matches (pass); for the review phase, candidate plus required
                        evidence plus reviewer disposition all bind (pass); for the checkpoint phases, the
                        staged view or the tip/chain/partition/cumulative/leftover observations all match
                        (pass), 1 mismatch (digest, context binding, bytes/mode/status drift, missing or
                        unexpected paths, undeclared or changed foreign delta, a moved HEAD or tip, a wrong
                        parent, an extra or missing commit, a partition violation, lost foreign staging,
                        a protected report for another pair or with tampered bytes, report or evidence-set
                        digest mismatch, a criterion, reviewer, assessment or candidate binding
                        mismatch, a machine blocker, or a non-pass reviewer disposition), 2 incomplete
                        (unreadable inputs, an unrecapturable view, missing required evidence, reviewer
                        record, or operator expectation, a missing checkpoint head or protected report, a
                        protected report without a declared digest, or a missing or unreadable report).

```
<!-- END GENERATED -->

### `aw-swe receipt capture --help`

<!-- BEGIN GENERATED: stdout of `aw-swe receipt capture --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
receipt capture:
  Use when freezing a candidate snapshot for later review/checkpoint verification. The context
  JSON must carry the exact version `aw-swe-receipt-context-v1`. Freezes the candidate delta between the approved base in the context and one observed view: raw worktree bytes
  (--view worktree), the staged blob bytes actually in the index (--view index), or the blobs in a head tree
  (--view head, --head <oid> defaults to HEAD). Output is one versioned JSON receipt on stdout with a
  domain-separated candidate digest: in-scope inventory entries (add/modify/delete tombstones with base and
  candidate mode + SHA-256) are kept separate from out-of-scope foreign delta, which is listed distinctly and is
  never absorbed into the candidate. In the worktree view, an untracked file matching .gitignore is included only
  when the approved scope (or its forbid list) covers it; ignored out-of-scope noise is never delta. Capture is read-only: it runs no clean filters, never refreshes or writes
  the index, and moves no ref. Keep the context and receipt files outside the worktree (or ignored), or they
  appear as foreign delta themselves.
  --context <file>        Caller-supplied approved context JSON: identity, expected base/ref/tip, the approved
                          scope commit whose manifest is read (never the candidate copy), and any declared
                          foreign paths. Expected values are never taken from the receipt being produced.
  --view <view>           worktree, index, or head.
  --head <oid>            Full commit OID for --view head only.
  Schema: skills/aw-swe-schema/references/receipt-context.md (repo path; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe receipt capture --context <approved-context.json> --view worktree

Exit codes:
  receipt capture:        0 receipt printed, 2 incomplete (unreadable context or scope manifest, unresolvable base/ref,
                        unsupported entry or view, or usage error).

```
<!-- END GENERATED -->

### `aw-swe receipt verify --help`

<!-- BEGIN GENERATED: stdout of `aw-swe receipt verify --help`; do not edit by hand -- regenerate with `cargo xtask docs cli` -->
```text
receipt verify:
  Use when re-checking a frozen receipt: candidate match, review binding, or a checkpoint phase.
  Recaptures the receipt's view and compares it entry by entry against the frozen receipt under a fresh
  caller-supplied context, printing a JSON diagnostic. The receipt is first checked against its own digest and
  then bound field by field to the context (attempt, base, tip, scope commit and manifest digest, foreign
  allowance) before any recapture, so a stale receipt replayed into a new context is a mismatch, never a pass.
  The candidate phase stops there. The review phase additionally binds caller-required machine evidence and
  one reviewer record to the same candidate digest: every required run from the context must be present,
  each evidence report pointer must match the exact bytes under the artifact root, and the review record
  must bind the candidate digest, the caller criterion set, the exact evidence-set digest, the expected
  reviewer and assessment, and a pass disposition. Reports are verified by digest under the caller-assigned
  artifact root regardless of checkout location; no machine path enters a digest. The machine verdict and
  the reviewer disposition are reported as separate fields: machine evidence never creates a reviewer
  record, and a reviewer pass never erases a machine blocker or incomplete result. The pre-checkpoint phase
  reconciles the staged view against the frozen candidate (staged bytes/mode/path) and requires declared
  foreign staging to be preserved in the index. Preservation binds the staged foreign record frozen from the
  index at capture time, independent of the candidate capture view: a worktree-only foreign change is never
  reported as lost staging, and only staging removed or altered since capture is a preservation finding. The
  post-checkpoint phase reconciles the target ref tip, the
  linear parent chain from the base through the frozen head, each operator commit against its assigned
  partition (or the derived single commit when no partitions are declared), the cumulative tree delta
  against the candidate, and the leftover staged delta, which must be exactly the declared foreign staging.
  The verifier only observes: it never stages, commits, or moves a ref, and it certifies no operator grant.
  When the context requires a protected report, the post-checkpoint phase accepts only report bytes hashing
  to the declared digest whose base/head pair is the exact observed pair with a pass verdict; a report for
  another head, tampered bytes, or a missing head is never a pass. Verify never writes to the repository:
  ref, index, and worktree are unchanged across the call.
  --context <file>        Fresh approved context JSON (same shape as capture; the review phase also reads
                          criteria, required_evidence, reviewer_id, and assessment_id from it; the checkpoint
                          phases also read operator_id, checkpoint_partitions, expected_tip_oid,
                          expected_review_digest, protected_required, and protected_report_sha256).
  --receipt <file>        The frozen candidate receipt JSON printed by capture.
  --phase <phase>         candidate, review, pre-checkpoint, or post-checkpoint.
  --evidence <file>       Review phase only. One evidence record JSON; repeatable, one file per record.
  --review <file>         Review or checkpoint phases. The reviewer disposition record JSON. Without it the
                          review phase reports missing-review even when every machine check passed; a
                          checkpoint context that declares expected_review_digest requires it likewise.
  --artifact-root <dir>   Review or checkpoint phases. Root under which portable report pointers resolve.
  --protected-report <f>  Post-checkpoint phase only. Protected check result JSON bytes (from check
                          --changed <base> --head <tip> --protected-inputs --json) to bind by digest.
  Schema: skills/aw-swe-schema/references/receipt-context.md,
  skills/aw-swe-schema/references/receipt.md, and
  skills/aw-swe-schema/references/review-records.md (repo paths; installed under
  ~/.agents/skills/aw-swe-schema/references after `aw-swe skills install`).
  Example: aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase candidate

Exit codes:
  receipt verify:         0 candidate matches (pass); for the review phase, candidate plus required
                        evidence plus reviewer disposition all bind (pass); for the checkpoint phases, the
                        staged view or the tip/chain/partition/cumulative/leftover observations all match
                        (pass), 1 mismatch (digest, context binding, bytes/mode/status drift, missing or
                        unexpected paths, undeclared or changed foreign delta, a moved HEAD or tip, a wrong
                        parent, an extra or missing commit, a partition violation, lost foreign staging,
                        a protected report for another pair or with tampered bytes, report or evidence-set
                        digest mismatch, a criterion, reviewer, assessment or candidate binding
                        mismatch, a machine blocker, or a non-pass reviewer disposition), 2 incomplete
                        (unreadable inputs, an unrecapturable view, missing required evidence, reviewer
                        record, or operator expectation, a missing checkpoint head or protected report, a
                        protected report without a declared digest, or a missing or unreadable report).

```
<!-- END GENERATED -->

## Regenerating and checking

Regenerate this file from the current binary:

```text
cargo xtask docs cli
```

Check it without modifying it (drift exits 1, a capture or read
failure exits 2):

```text
cargo xtask docs cli --check
```
