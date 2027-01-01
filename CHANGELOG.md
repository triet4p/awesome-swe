# Changelog

## [Unreleased]

### Added
- Added a separate opt-in OMP extension installer (`integrations/omp/install-extension.ps1`) with preview, explicit consent, ownership inventory/hashes, idempotent reinstall, upgrade with modified-file conflicts, one-level rollback, disable/enable, duplicate user/project reporting, and inventory-owned-only uninstall; it writes only the managed extension directory, never touches OMP config, Git hooks, or the stable installer, refuses reparse/out-of-scope targets, recovers interrupted transactions, and ships a scratch-only lifecycle check (`integrations/omp/tests/install-lifecycle.ps1`).
- Added one filtered feedback-status projection (`aw-swe-feedback-view/1`, `integrations/omp/status.ts` and its status modules) to the opt-in OMP adapter: `/swe status`, `findings`, `explain`, `coverage`, `report`, and read-only `config` read the same consent- and binding-gated live state, render to the TUI through `ctx.ui.setStatus`/`notify` only when UI support is observed, and otherwise deliver an honest headless report; stale, resolved, and coverage-loss states stay distinct, and `session_stop` allows termination while preserving pending, gap, and caller-reported blocker meaning without blocking or waking the agent.
- Added thin prepare-time guidance to the opt-in OMP adapter (`integrations/omp/guidance.ts`, `integrations/omp/guidance-contract.ts`, `aw-swe-guidance/1`): `registerOmpExtension` returns a policy-selected, quoted-data message on the `before_agent_start` prepare path only after live caller/binding/candidate/consent/capability validation, confirms delivery on `turn_start` without `next_turn` wakes or system-prompt changes, dedupes re-entry by feedback fingerprint + recipient + attempt, ignores empty revive/non-assignments, and keeps unbound guidance generic and non-secret; documentation-only tasks and unmatched policies receive no guidance.
- Added a consent- and binding-gated delivery router at the OMP adapter boundary (`integrations/omp/delivery.ts`, `integrations/omp/delivery-contract.ts`, `aw-swe-delivery/1`): a projected feedback delta is validated at receipt and again before forwarding against observed identity, repository/view/candidate binding, work/attempt/revision, active recipient, and per-recipient consent; closed, stale, revoked, and owner-run outcomes stay distinct, closed children never reopen, sibling canaries stay on their recipient channel, shared-candidate or closed-child deltas go only to a caller with rights, and delivery is deduplicated by fingerprint + recipient + attempt with duplicate-suppressed and failure counts. Model wake stays report-only because `next_turn` remains unverified; trusted-file caller records are labeled replay and no CAS source is claimed.
- Added a pure planner-feedback projection at the OMP adapter boundary (`integrations/omp/feedback.ts`, `aw-swe-feedback/1`): it projects an unmodified `aw-swe-plan/1` or `aw-swe-plan-verification/1` report and caller candidate binding into a compact shape with per-item `requested`/`actual`/`coverage`/`origin`/`gap`/`next_step`, `consumer_needs_action`, filtered consumer labels, rule/source/scope, and preserved planner gaps. Origin distinguishes `ran`, `reused`, `joined`, and `miss_gap` without exposing state paths or receipts; missing grants keep gaps instead of measurements; wrong schemas/candidates and malformed reports are rejected; `guide`/`request_review` stay advisory and undelivered; default preview/plan/verification schemas, cold no-state behavior, and the observer wire are unchanged.
- The opt-in OMP observer now reports session-scoped capability state (`session_capability` status and `ObserverHandle.capabilityState()`) that separates installed files, loaded extension registration, and per-repo/session/view readiness. Engine handshake compatibility and observer-batch readiness are invalidated on session or root change, engine loss, or shutdown; an observer batch acknowledgement never becomes planner readiness; and observed OMP surface capabilities (`prepare`, `identity`, `ui_status`, `ui_notify`, `command`, `next_turn`, `stop`, `shutdown`, `rpc`) stay explicitly not ready or unsupported when unconfirmed. The existing observer batch wire protocol is unchanged.
- Added an opt-in `cargo xtask release-package --verification-reference` route that writes a separately named, checksummed `2.0.0-alpha.6` verification reference ZIP with the source-built binary, catalog lock, plan and verification schemas, guide/CLI docs, and cold replay plus verification-state fixtures; it does not include the installer or change the stable, planner, or earlier reference packages.
- Added an opt-in `--verification-state <dir>` to `aw-swe plan --execute --runner-spec <caller-spec.json>` for reusing or joining equivalent native measurements from a caller-owned local state directory. The flag requires `--execute` and never substitutes for a caller grant; omitting it preserves M3 cold behavior and the `aw-swe-plan/1` report byte-for-byte. Opt-in emits a separate versioned `aw-swe-plan-verification/1` report (`schema/plan-verification-v1.schema.json`) with explicit `ran`/`reused`/`joined`/`miss_gap` provenance, linked original run, true invocation counts, and unchanged `execution_shadow_only` authority; `preview`, `check`, and `receipt` lanes do not read this state.
- Added an opt-in headless `aw-swe plan --root <dir> [--base <B> --head <H>] --boundary <name> [--json]` command with a separate versioned `aw-swe-plan/1` report (`schema/plan-v1.schema.json`) that keeps pre-run obligations/actions separate from an optional execution shadow. Default plan formation runs no verifier, tool probe, plugin, or model, and exit `0` means only that a plan was formed or read. `--execute` is a request only: it requires a bound full-OID pair and a caller-owned `--runner-spec` outside `--root` granting an exact-bound runner and permissions; execution reports `pass`/`blocked`/`incomplete` with `execution_shadow_only` authority, never review or merge authority. The runner spec can also grant caller-owned trusted external contracts and a digest-bound permitted invocation list for `external` lanes; native discovery must resolve to the exact absolute `runner.executable` (or its digest); blocked findings are distinguished from incomplete measurements (a clean-but-undischarged required row never yields a pass), and failed head-content/diff extraction reports a fixed gap with unchecked `missing_targets`. Preview, observer, plugin, check, and receipt v1 remain unchanged.
- `aw-swe preview` now states a discovery-derived suggested profile with its reason, distinguishes it from the default profile in use and any declared or invalid local `.swe/config.toml` state, includes an explicit `next_step` for every rule row (actionable for gap/undetermined/conflict states), and reports mixed package inventory in local mode as well as base/head mode; exit `0` still means only that a read-only preview was emitted.
- Added a read-only `aw-swe preview --root <dir> [--base <B> --head <H>] [--json]` command with a separate versioned `aw-swe-preview/1` JSON report (`schema/preview-v1.schema.json`), text/JSON agreement, and strict major/unknown-field rules. It explains effective sources, the full rule inventory, planned axes, packages, proposals, gaps, and limits without running gates or writing anything; a complete pair of full commit OIDs is required for base/head mode, and exit `0` never claims a `check` pass.
- `batch_result` status from the opt-in OMP observer now includes filtered primary worktree view evidence (`head_oid`, `index_oid`, `view`, `entry_count`, `entries_sha256`) from the observer batch output; missing view metadata degrades to absent fields, and no file contents or raw engine diagnostics are exposed.
- Added an opt-in Windows x64 `2.0.0-alpha.3` OMP reference-package route with an inventoried source-built binary, OMP and Git adapters, and pre-load digest/trust guidance; it does not publish, install globally, or change the stable or alpha.1 package routes.
- Added a packaged, strict external-root file caller source for explicit OMP pilots; it accepts only caller records whose caller and target identities are independently observed by OMP and fails closed on malformed records or a source root inside the observed checkout.
- Added optional OMP caller binding only when a trusted caller source independently proves exact caller and target runtime identities; caller-context handoffs also require a matching assignment consumed in an earlier source read, and spawn/agent lifecycle events never imply handoff.
- Added an explicitly loaded OMP observer extension that batches filtered tool-result metadata to a caller-selected `aw-swe observer batch` binary and root; missing identity, snapshot, or wait capability stays unknown.
- Added an opt-in Git post-commit hook and caller-invoked boundary consumer that carry immutable commit OIDs into the existing read-only observer reconciliation path; the adapter never replaces hooks or gates a commit.
- Added a read-only `aw-swe observer batch --root <trusted-root>` endpoint that flushes bounded observer events against fresh Git views and reports unknown cross-run history instead of replaying completion.
- Added the opt-in `cargo xtask release-package --reference` command for a separately named, checksummed baseline ZIP; it does not publish the package or include the stable installer.
- Documented the opt-in reference-package baseline workflow, including checksum verification, replay, and sandbox cleanup.
- Added a PowerShell baseline replay runner that uses an explicitly selected `aw-swe` binary and disposable scratch repositories to record local fixture outcomes.

### Changed
- The `aw-swe-preview/1` validator now follows last-wins JSON semantics for duplicate `explanation` and `inventory` container keys when extracting raw row version lexemes, so externally supplied reports whose final duplicate container is valid are accepted consistently with the Draft 7 schema and serde JSON parsing; non-object rows in the effective inventory remain invalid.
- The `aw-swe-preview/1` Draft 7 schema and validator now use the same explicit ASCII-whitespace definition (space, tab, LF, VT, FF, CR) for the actionable `next_step` check on `gap` and `undetermined` rows: a step must contain at least one character outside those six characters, so Unicode whitespace such as U+0085 or U+FEFF counts as actionable while ASCII-whitespace-only steps are rejected by both surfaces; `selected` and `skipped_not_applicable` rows keep their existing laxness.

## [1.0.4] - 2026-12-25

### Changed
- The Ruff version recorded in `tools/ruff.lock` and in `aw-swe.lock` (`[tools.ruff] version`) is now a **minimum** instead of an exact pin: a check accepts any Ruff at least that version (`>=`) and records the observed version on the run, so a repository that has moved to a newer Ruff (for example through uv) no longer fails the pin check or stays advisory-only merely for outrunning the embedded version. An observed Ruff older than the minimum is still a `CFG-002` finding with the run incomplete, a below-minimum Ruff first on `PATH` is still never skipped for a satisfying one later, and a lock whose recorded minimum is above the observed version still reports `mismatch`. Existing lock files keep their format and meaning of the recorded number only changes from "exactly this" to "at least this", so no lock migration is needed. One narrow false-positive fix rides along: on the protected-inputs lane, a `RUF100` finding whose non-enabled codes are enabled by the repository's own Ruff config at the base (`ruff.toml`, `.ruff.toml`, or `pyproject.toml` `[tool.ruff]` `lint.select` / `extend-select`) is now dropped, because under that config the `noqa` directive is live and only the isolated catalog-floor selection (`--select F401,RUF100`) made it look unused; the floor selection itself is unchanged.

## [1.0.3] - 2026-12-22

### Added
- The guide now documents how to adopt `aw-swe.lock` (vendor with `catalog init`, verify with `doctor`, and read the lock outcome in `check` reports) and a diagnostic close-out procedure for wide ranges whose catalog arrived partway through the range: approve the starting commit independently, run a separate check for the later segment, and cite both reports with a prose note for the earlier segment. The original wide-range verdict is unchanged; the guide does not present a segmented verdict as an available feature.
- `catalog init` now writes an `aw-swe.lock` file beside the vendored `rules/` directory whenever the run is conflict-free. The lock records the binary version, the number of vendored rule files and a digest of their contents, and the pinned Ruff version, so later checks (and users) can tell whether the vendored catalog still matches what was installed. A run that reports conflicts leaves any existing lock untouched and says so in its output; re-running with `--force` rewrites the vendored files and the lock together. `check --protected-inputs` and `doctor` now verify that lock: the protected check reads the pinned Ruff version from the lock at the base commit (never falling back to `tools/ruff.lock` when a lock is present but unreadable), recomputes the catalog digest from the committed files, and records the outcome in the report; `doctor` reports the same verification for a catalog directory. A mismatch or unreadable lock fails the check naming `aw-swe.lock` with the expected and actual digests, and once committed the lock is a protected input, so editing it in a change is flagged like other gate inputs. Repositories without a lock keep the previous behavior.
- `check --protected-inputs --gates` can now run the gate commands a repository declares in `gates.toml` at the base commit. The flag is opt-in (without it, behavior and reports are unchanged) and requires `--protected-inputs`. Each gate runs directly without a shell, in a clean copy of the checked change, with a bounded running time and bounded captured output; only a digest of the output is recorded in the report, never the output itself. A gate that fails blocks the check, while a missing, hanging, or otherwise unclassifiable gate makes it incomplete, and the report names each gate with its outcome. Editing `gates.toml` in a change is flagged like other protected inputs, and a gate that runs Ruff is checked against the version pinned in `aw-swe.lock` when one is present.

## [1.0.2] - 2026-12-20

### Added
- New `catalog init` command vendors the rule records embedded in the binary into a repository's `rules/` directory (`aw-swe catalog init [--root <dir>] [--only <id,id,...>] [--trigger <t,...>] [--force] [--json]`), so a downstream repository can satisfy `check --protected-inputs` without copying files from the upstream source by hand. It writes only `rules/*.toml`, never reads the worktree catalog as its source, and never deletes a file or creates a commit; a file that differs from the embedded record is kept and reported as a conflict (exit 1) unless `--force` overwrites it. Doctor replay fixtures and `tools/*.lock` pins are not embedded and are not vendored by this command: copy them by hand from the upstream source repository where `check` or `doctor` needs them. A smaller subset is supported — for example the `git` records a Go repository needs — because a protected check requires a record only when its check actually runs, and the report shape is specified in the `aw-swe-schema` skill's new `catalog-report.md` reference. Upgrading: install 1.0.2, then re-run `aw-swe skills install` so the install marker records `1.0.2` and the bundle (twenty-six files across eight folder skills) is refreshed.

### Changed
- `check --protected-inputs` now requires a rule record at the base commit only when the corresponding check actually runs for the checked pair: the suppression, Ruff pin, and file-budget records are required only when a changed Python file is present, and the scope record only when a scope evaluation is requested. A repository without those records at the base (for example a Go-only change) is no longer reported incomplete for records that would never be used; a record that does apply but is missing or invalid at the base still reports incomplete and names its path.

## [1.0.1] - 2026-12-20

### Added
- New `aw-swe-schema` skill in the default skills bundle: a reference map to fifteen per-format references (plugin manifest and rule records, plugin context/result JSON, receipt context/receipt/evidence/review records, scope manifest, seam, policy, exception grants, and the doctor/check/audit/skills-marker JSON surfaces), each with exact field tables and a worked example. Upgrading an existing skills home: re-run `aw-swe skills install` to receive the new skill; the install marker version is now `1.0.1`, and the bundle now carries twenty-five files across eight folder skills. Each lane's flow skill now promotes its everyday commands and points to the matching schema reference instead of repeating field tables.
- Each command now prints only its own help section: `aw-swe check --help` (likewise `-h` or `help` after any lane or subcommand, such as `aw-swe scope seam derive --help`) shows that command's options and exit codes and exits 0, while `aw-swe --help` still prints the full usage for every command. Each lane's help now also states when to use it, its key prerequisites and constraints, and pointers to the matching `aw-swe-schema` reference (installed under `~/.agents/skills/` after `aw-swe skills install`), the plugin JSON schemas, and the `plugins/acme-tools` example where they apply.
- `scope init` now accepts a glob that matches nothing yet when its literal prefix points at a path or directory already existing at the base, so a new file type under an existing directory can be scoped before its first file is created. Exact paths and wildcard-leading globs still must match a path existing at base.

## [1.0.0] - 2026-12-17

### Changed

- The workspace version is now `1.0.0`. Upgrading an existing
  skills install: run `aw-swe skills install` again so the
  install marker records `1.0.0`.
- The README is now a short install and quickstart page; the
  worked examples and trust guidance moved to `docs/guide.md`
  and the build documentation to `docs/development.md`. The
  command and rule references stay generated (`docs/cli.md`,
  `docs/rules.md`).
- The default skills payload embedded in `aw-swe skills install`
  is now seven folder skills under `skills/` (`aw-swe-cli` router
  plus `aw-swe-check`, `aw-swe-scope`, `aw-swe-receipt`,
  `aw-swe-catalog`, `aw-swe-plugin`, and
  `aw-swe-skills-distribution`; nine files including two
  references). The previous six flat rule files and the flat CLI
  guide are gone from the payload; a home already carrying them
  keeps those legacy files (the new bundle does not delete files
  it no longer lists) — remove them by hand after comparing the
  new install marker.
- Workflow orchestration and the drawio plugin moved to CAS
  ([triet4p/coding-agent-stacks#1](https://github.com/triet4p/coding-agent-stacks/pull/1),
  merged as `dfe9d22`): `plugins/agent-workflow/` and
  `plugins/coding-agent-stacks/` are removed here, the `workflow`
  and `workflow-bundle` release-check gates are retired, and the
  drawio cases left the `plugin-v1` gate (the sample
  `plugins/acme-tools/` plugin stays). See decision 86 in
  `docs/research/86-cli-connector-skills-decision.md`, which
  supersedes the ownership parts of decision 85.
- For new assignments started from the first-party workflow entry
  in this repository, `aw-swe receipt` capture/verify is now the
  canonical freeze and verification carrier across the candidate,
  evidence, review, and checkpoint phases (reviewer and operator
  keep their own records and dispositions). The candidate
  manifest is demoted to a fallback/rollback carrier, used only
  when receipt verification is incomplete or unproven and always
  with a fresh review on the current candidate; the `workflow`
  release-check harness is receipt-primary, with manifest
  comparison kept only as labelled rollback-path coverage. This
  changes the repository entry point only and installs nothing
  into a live home.
- Python legibility coverage in `doctor --coverage` is now
  bound to `SUP-001`: the broad-suppression predicate's own
  completed run over the changed Python files is the
  evidence (also stamped on check reports as
  `sup-001:python-suppression`), so a green Ruff run no
  longer substitutes for it. Stale inline `# noqa: F401`
  findings remain bound to `SUP-003` as separate
  supplementary evidence.
- In a protected check, plugin files are now judged from the
  bytes at the named `--head` tree: the plugin runs against
  a host-materialized copy of that tree, so uncommitted
  working-tree edits can no longer change the verdict for
  that head. An offered file that is missing or not a
  regular file at head now reports the check incomplete
  instead of being silently skipped.

### Added

- `aw-swe --version` (alias `-V`) prints
  `aw-swe 1.0.0`, taken from the package version.
- `install.ps1` installs the pinned Windows x64 release zip:
  it verifies the SHA-256 checksum before extracting, puts the
  install directory on the user `PATH`, adds an `aw-swe`
  profile function, and rolls back on failure. See
  `docs/guide.md`.
- `cargo xtask release-package [--output <dir>] [--allow-dirty]`
  builds the locked release binary and writes
  `aw-swe-cli-1.0.0.zip` (the executable plus README, changelog,
  and docs at their real relative paths), its `.sha256`
  sidecar, and a copy of `install.ps1`. It refuses a dirty
  tracked tree unless `--allow-dirty` is passed.
- Added a versioned first-party workflow bundle at
  `plugins/agent-workflow` (`bundle.json` plus `README.md`), carrying
  the canonical `agent-workflow` and `aw-swe-implement-atomic-task`
  skills for one-way install via
  `aw-swe skills install --source plugins/agent-workflow`, and a
  standalone `cargo xtask release-check workflow-bundle` gate proving
  the isolated-home install against the canonical inventory, drift
  refusal, wrong-source refusal without default fallback, sentinel
  preservation, and wrong-source marker detection. The bundle is not
  part of the embedded default bundle.
- Added the checkpoint phases of `aw-swe receipt verify`
  (`--phase pre-checkpoint` and `--phase post-checkpoint`): the
  staged view is reconciled against the frozen candidate before
  the operator commits, and after the commits the target ref
  tip, the linear parent chain from the base, each commit's
  assigned partition (or the derived single commit), the
  cumulative tree delta, and the leftover staged delta are
  reconciled, with declared foreign staging required to survive
  untouched. A required protected report is accepted only when
  its bytes hash to the caller-declared digest and bound the
  exact base/head pair with a pass verdict. Wrong parent or
  tip, an extra commit, a wrong path/mode/bytes in a commit,
  a violated partition, lost foreign staging, and a protected
  report for another head or with tampered bytes each fail with
  a distinct reason; a missing head is incomplete, never a
  pass. The verifier only observes: it stages nothing, commits
  nothing, and moves no ref.
- Added the review phase of `aw-swe receipt verify`
  (`--phase review` with repeatable `--evidence`, one `--review`
  record, and a caller-assigned `--artifact-root`): machine
  evidence records bind to the frozen candidate digest and to the
  exact report bytes under the artifact root, and a reviewer
  record binds the candidate, the caller criterion set, and the
  exact evidence set digest. The required evidence set, criteria,
  and expected reviewer and assessment come from the caller
  context, never from the records themselves. The machine verdict
  and the reviewer disposition are reported separately, so a
  machine pass never stands in for a reviewer record and a
  reviewer pass never erases a machine blocker or incomplete
  result. Altered report bytes, an altered criterion set, a
  missing required run, a missing or non-pass reviewer record,
  and reuse after candidate, attempt, or assessment changes each
  fail with a distinct reason.
- Added `aw-swe receipt capture` and `aw-swe receipt verify`
  (candidate phase): capture freezes the delta between an approved
  base and the raw worktree bytes, the staged index blobs, or a head
  tree as a versioned JSON receipt with a domain-separated candidate
  digest, keeping in-scope inventory (including delete tombstones)
  separate from out-of-scope foreign delta. Verify binds the receipt
  to a fresh caller-supplied context (attempt, base, tip, scope
  commit and manifest digest) and recaptures the view, exiting `0`
  on no drift, `1` on a distinct mismatch reason, and `2` when
  inputs or the view are incomplete. Both commands are read-only:
  no clean filters run, the index is never rewritten, and no ref
  moves.
- Added a portable agent-workflow contract skill under
  `plugins/agent-workflow/agent-workflow/` (coordination entry plus
  role and evidence/checkpoint references) defining common
  input/output identity, capability authority limits, and Light/Full
  completion rules against existing `aw-swe` checks. The files are
  source in the repo only: nothing installs them by default and the
  embedded default bundle is unchanged.
- Added an opt-in local pack under
  `plugins/coding-agent-stacks/skills-omp/` (thirteen skills:
  the pilot three plus ten more, with their references and
  templates) and `plugins/coding-agent-stacks/roles/` (eight
  role cards, a separate copy step the skills installer never
  performs). Install is explicit `--source` into a home you
  control; the embedded default bundle is unchanged.
- Added a versioned local skills bundle under
  `plugins/coding-agent-stacks/skills-pilot/` carrying three skills
  (`tester`, `implement-atomic-task`, `drawio-architecture-diagram`)
  for explicit `aw-swe skills install --source` use: `tester` points
  only at already-bound predicates, `implement-atomic-task` leaves
  routing and gate authority with the caller, and the draw.io skill
  reuses the shared checker pack. Installing it in an isolated home
  is opt-in only; the embedded default bundle is unchanged.
- Added a sample protocol-1 plugin pack for draw.io diagrams
  under `plugins/coding-agent-stacks/drawio/`: one predicate
  (a cell id repeats within a single diagram page) with
  green/red author fixtures, where an unchanged or cross-page
  repeat is not a finding and unjudgeable source (broken XML or
  compressed/non-editable diagrams) reports incomplete instead
  of passing. It is sample data, not activated by default;
  projects opt in by committing it under `.swe/plugins/drawio/`.
- Added agent guidance for choosing an `aw-swe` lane: this README
  now leads from intent to the right lane and points at the CLI
  reference for exact spellings, and the new `skills/aw-swe-cli.md`
  guide covers choosing the base/head pair, keeping a derived seam
  draft distinct from an approved seam, and preserving findings
  and `runs[]` from JSON reports. The guide is installed only
  through an explicit local bundle, not the embedded default.
- Added `docs/cli.md`, a CLI reference generated from the
  `aw-swe --help` output of the current binary, with a short
  lane-choosing guide kept separate from the generated text.
  `cargo xtask docs cli` regenerates it and
  `cargo xtask docs cli --check` fails on drift, so the
  documented flags and exit codes cannot silently diverge
  from the binary.
- Added `aw-swe audit --metrics`, a report-only measurement
  command with no gate: per declared boundary it reports
  coupling `Ca`, `Ce`, fan-in, and instability
  `I = Ce/(Ca+Ce)`, plus per-file fan-out as a histogram and
  top-20 ranking, from the direct-edge graph bound at the
  base and built at the head; and per approved use case it
  reports the change surface — the distinct paths the
  resolved diff actually touches (both rename ends and
  deletions included) partitioned by the approved seam. A
  metric whose facts are missing (no declared boundary or
  incomplete graph, no use case or approved seam, unresolved
  diff; instability alone when `Ca + Ce` is zero) is reported
  `undefined` with its reason, never as a fabricated zero,
  while an observed zero stays a number. Metric values never
  decide the exit code and never change a `check` or `doctor`
  verdict, finding, row, or counter; only usage and
  unresolvable-input errors exit `2`. No threshold is
  introduced and no required harness or receipt is retired.
- Added `cargo xtask release-check r6`, the fifteen-group
  aggregate that runs the fourteen `r5` groups in order
  followed by `cpp-floor`, each exactly once over one shared
  preflight, build, and scratch root with a namespace per
  group and failures attributed to their group. It needs
  everything `r5` needs plus the C++ toolchain pinned in
  `tools/cpp-floor.lock`, validated at preflight, and never
  downloads tools; it exits `0` only when every group ran and
  matched, `1` on evidence mismatch, and `2` on preflight,
  build, or unbuildable-case failure, with infrastructure
  failure outranking mismatch and no group skipped after
  shared setup. The `r5` aggregate keeps its fourteen-group
  scope and needs no C++ toolchain.
- Added `cargo xtask release-check cpp-floor`, the standalone
  prepared-group suite for the C++ floor. It builds `aw-swe`
  once and runs it in protected-inputs mode and through
  `doctor --coverage` over independent real-fixture base/head
  commits under one pin and one scratch namespace: acyclic,
  cycle-closing, and legacy include edges, measured zero and
  unconfigurable CTest collection, stage-mapping drift,
  broad and near-miss suppression, format drift, compiler
  and tidy-only diagnostics, a partial compilation database,
  a drifted pin, a missing-tool child, a head-side pin edit,
  and a head-only declaration gaining no legs, plus doctor
  clean, zero-gap, partial-database-gap, and undeclared
  pairs. One joint fixture base declares all four floors
  under a single policy and proves one real
  `doctor --coverage` report over a clean four-language head
  exiting `0` with every language/axis row covered, and a
  head whose C++ include
  extraction fails exiting `2` with only the C++ graph row
  gapped. Exit is `0` when every case matched, `1` on
  evidence mismatch attributed to its case, and `2` on
  preflight, build, or unbuildable-case failure (including
  an unresolvable pinned C++ toolchain), with infrastructure
  failure outranking mismatch. It needs the exact Clang,
  CMake, and Ninja executables pinned in
  `tools/cpp-floor.lock` already provisioned locally; it
  never downloads tools.
- Added the opt-in C++ floor for the protected check. A base
  `[cpp_floor]` declaration in `.swe/policy.toml` (CMake
  project and recipe, build units and their directories,
  the trusted style and tidy configs, one stage, and
  `tools/cpp-floor.lock`) binds the pinned toolchain probe
  (`CFG-002`), new direct-include cycles over the declared
  units (`DEP-001`), broad `NOLINT` forms on changed lines
  (`SUP-001`), format drift, compiler and clang-tidy
  diagnostics, and fresh CTest collection listing plus stage
  mapping as data (`TST-006`) at the base only; head-side
  declaration, pin, workflow, recipe, or config edits gain
  nothing and stay `CFG-001`. Missing or mismatched tools
  and a missing, stale, or partial compilation database or
  collection are required gaps (`2`) that keep measured
  findings, while a new cycle, a broad suppression, a
  format/compiler/tidy diagnostic, and a completed zero
  collection are measured findings (`1`); listing never runs
  test bodies. `doctor --coverage` reports the three C++
  axes from the same runs — a language the base does not
  declare contributes no rows, a missing unit or a measured
  zero gaps only its own row, and a native pass on its own
  never covers an axis.
- Added `cargo xtask release-check r5`, the fourteen-group
  aggregate that runs the thirteen `r4` groups in order followed
  by `java-floor`, each exactly once over one shared preflight,
  build, and scratch root with a namespace per group and
  failures attributed to their group. It needs everything `r4`
  needs plus the Java toolchain pinned in
  `tools/java-floor.lock`, validated at preflight, and never
  downloads tools; it exits `0` only when every group ran and
  matched — the three-language doctor matrix included — `1` on
  evidence mismatch, and `2` on preflight, build, or
  unbuildable-case failure, with infrastructure failure
  outranking mismatch and no group skipped after shared setup.
  The `r4` aggregate keeps its thirteen-group scope and needs
  no Java toolchain.
- Added `cargo xtask release-check java-floor`, the standalone
  prepared-group suite for the Java floor. It builds `aw-swe`
  once and runs it in protected-inputs mode and through
  `doctor --coverage` over independent real-fixture base/head
  commits under one pin and one scratch namespace: graph
  acyclic/cycle/legacy edges, measured zero, failing, and
  compile-blocked Surefire collection, broad and near-miss
  suppression, stage-mapping drift, incomplete graph
  extraction, pin drift, missing-JDK and missing-Maven
  children, a head-side pin edit, and a head-only declaration
  gaining no legs, independent native probe heads for formatter
  drift, a plain `javac` error, and an Error Prone-only
  diagnostic over a javac-accepted source — each judged at its
  true `0`/`1`/`2` exit beside a clean control and a
  wrong-formatter-pin gap — plus doctor clean, failing-covered,
  zero-gap, and undeclared pairs. One joint fixture base
  declares the Python, Rust, and Java floors under a single
  policy and proves one real `doctor --coverage` report over a
  clean three-language head exiting `0` with every
  language/axis row covered, and a zero-collecting Java stage
  (over Java that still compiles and formats clean) exiting
  `2` with only the Java stage row gapped while Python and
  Rust stay covered. Exit is `0` when every case
  matched, `1` on evidence mismatch attributed to its case,
  and `2` on preflight, build, or unbuildable-case failure
  (including an unresolvable pinned Java toolchain), with
  infrastructure failure outranking mismatch. It needs the
  exact JDK, Maven, and plugin artifacts pinned in
  `tools/java-floor.lock` already provisioned locally; it
  never downloads tools.
- Added the opt-in Java floor for the protected check. A base
  `[java_floor]` declaration in `.swe/policy.toml` (Maven
  project and profiles, the graph slices, one stage, and
  `tools/java-floor.lock`) binds the JDK/Maven toolchain pin
  (`CFG-002`), new package/slice import cycles (`DEP-001`),
  broad `@SuppressWarnings` forms on changed lines
  (`SUP-001`), and actual per-module Surefire collection over
  the declared scope plus stage mapping as data (`TST-006`)
  at the base only; head-side declaration, pin, workflow, or
  catalog edits gain nothing and stay `CFG-001`. Missing or
  mismatched tools and incomplete extraction or collection
  are required gaps (`2`) that keep measured findings, a
  completed zero-executed collection and failing tests are
  measured findings (`1`), and `doctor --coverage` reports
  the three Java axes over their requested graph paths,
  `module:`/`profile:` scope tokens, and changed Java files
  — a failing collection still covers its row, a zero
  collection gaps it. The same protected check also runs the
  pinned formatter in check-only mode, plain `javac`, and the
  pinned Error Prone plugin over changed declared Java
  sources using the base toolchain pin: drift and compiler or
  lint diagnostics become path/line/message findings with
  native-code rule ids and required-run evidence, while a
  missing tool or wrong pin is an incomplete gap (`2`) with
  `CFG-002` and never a native pass standing in for the
  graph, stage, or suppression legs. A compile error that
  also prevents a declared test stage keeps its diagnostic
  and gaps the check at `2` rather than downgrading it to
  a `1`. Native Maven runs
  execute offline over a head snapshot materialized from
  git objects; they run candidate test code in the protected
  job and are not a sandbox.
- Added `cargo xtask release-check r4`, the thirteen-group
  aggregate that runs the ten `r3` groups in order followed by
  `plugin-v1`, `skills-install`, and `skills-content`, each
  exactly once over one shared preflight, build, and scratch
  root with a namespace per group and failures attributed to
  their group. It needs everything `r3` needs plus the plugin
  Python interpreter validated at preflight, exits `0` only
  when every group ran and matched, `1` on evidence mismatch,
  and `2` on preflight, build, or unbuildable-case failure,
  with infrastructure failure outranking mismatch and no group
  skipped after shared setup. The `r3` aggregate keeps its
  ten-group scope.
- Added `cargo xtask release-check skills-content`, the standalone
  acceptance suite for the six skill files the binary installs
  by default. It installs the embedded bundle into an isolated
  fixture home and checks the installed payload itself: exactly
  the six expected files in the directory and the install
  marker, installed bytes matching the checkout with
  independently recomputed hashes, the required per-file shape
  (slug and `Use when …` trigger in the front matter, bounded
  body, non-binding statement, a `For verifier usage, run
  aw-swe --help` pointer with no stale `aw-swe explain`
  reference, and an instruction to set `base` before verifying),
  and the final verify line, which must be exactly
  `aw-swe check --changed "$base"` as the last non-empty line
  of the final code block — the bare form without `"$base"`
  mismatches and fails naming the file.
  It then requires a clean status reporting every file matched
  and, after one installed file is hand-edited, drift reported
  for exactly that path. Exit is `0` when every case matched,
  `1` on evidence mismatch, and `2` when a case could not be
  built or run.
- Added `cargo xtask release-check skills-install`, the standalone
  acceptance suite for `aw-swe skills install` and
  `aw-swe skills status`. It runs the built binary in isolated
  fixture homes: the embedded default bundle installed offline
  and checked against the checkout inventory, version, and
  independently recomputed hashes; an explicit `--source`
  override; edited and missing files reported as drift by path;
  and missing or invalid explicit sources refused without a
  marker or fallback. Exit is `0` when every case matched, `1`
  on evidence mismatch, and `2` when a case could not be built
  or run.
- Added the embedded default bundle to `aw-swe skills install`:
  run without `--source`, it installs the six files in
  `skills/` from inside the binary at the binary's version, with
  no source tree or network needed, through the same install
  path and marker as an explicit `--source` bundle. An explicit
  source is still used exactly as given and never falls back to
  the default.
- Added `aw-swe skills status`, which judges the installed
  skills directory against the `.aw-swe-skills.json` marker
  left by the last install: it reports the marker version and
  rehashes every marker-listed file as matched, edited, or
  missing, by path. Files outside the marker are not drift, a
  missing file is distinct from clean, and a missing or
  invalid marker is never reported clean. Status never
  writes or reinstalls. Exit is `0` clean, `1` drifted or
  missing/invalid marker, `2` usage error or unresolvable home.
- Added `aw-swe skills install --source <dir>`, which installs a
  local skills bundle directory into `~/.agents/skills` (home
  resolved from `HOME`, then `USERPROFILE`). The bundle's
  `bundle.json` names its version and payload inventory; paths
  are validated at both the reader and the writer so nothing
  escapes the bundle or the destination. Payload files are
  written first, then `.aw-swe-skills.json` records the bundle
  version and each file's SHA-256; a failed install writes no
  marker, never falls back to another source, and leaves files
  outside the bundle untouched. URL sources are refused in this
  build. Exit is `0` installed, `2` not installed.
- Added `cargo xtask release-check plugin-v1`, the standalone
  acceptance suite for protocol-1 plugins. It builds `aw-swe`
  once and judges real fixture repositories whose base declares
  the sample plugin: unique, duplicate, registry-only, and
  docs-only convention heads; plugin trees rewritten, deleted,
  or added at the head while the base bytes still judge;
  required plugin failures (invalid output, timeout, undeclared
  rules, missing runs, wrong protocol, invalid coverage, and
  colliding declarations) exiting the child check `2` with
  their reason; and `aw-swe plugin test` over the sample, the
  frozen template replayed under the protected host, and
  scratch plugins that must be rejected. It needs Git, the
  pinned Ruff, a wrong-version Ruff for the shared harness, and
  a provisioned Python interpreter (`AW_SWE_PYTHON` or `python`
  on `PATH`); a missing or invalid interpreter fails the suite
  preflight with exit `2`.
- Added `aw-swe plugin test <dir>`, the author test for protocol-1
  plugins. It runs the plugin directory you name — trusted local
  code, executed with your permissions, never modifying that
  directory — over fixture-local scenarios taken from each rule
  record's green/red fixtures (or one empty scenario), twice per
  scenario. Output is judged by the same host rules as the
  protected check: malformed output, undeclared rules, missing
  or incomplete runs, coverage mismatches, and timeouts fail;
  the two runs must agree; the rule under test must not fire on
  its green tree; and any file the plugin creates, modifies, or
  deletes inside the fixture tree is rejected. Exit is `0` for a
  valid plugin, `1` when the plugin fails an author check, and
  `2` when the test cannot run. This is not a sandbox: only
  writes inside the fixture tree are observed, and the protected
  check still runs only plugins read from the base tree.
- Added plugin execution to `aw-swe check --protected-inputs`: when
  the base commit declares plugins under `.swe/plugins/<name>/`,
  the check spawns each one from its base bytes under its declared
  timeout, offers it the changed files matching its `applies`
  patterns, and merges its findings into the report under
  `local/<name>/<ID>` rule ids at the severity bound at the base.
  Invalid plugin output, undeclared rules, missing required runs,
  and timeouts make the check exit `2` without hiding findings
  already measured. Plugin code that exists only at head or in the
  worktree is never executed, and a check whose base declares no
  plugin is unchanged.
- Added the versioned plugin wire contract, protocol major 1: the
  `plugin.toml` manifest shape and the host-to-plugin context and
  plugin-to-host result JSON shapes, validated by the host from the
  same types that generate the published schemas at
  `schema/context.schema.json` and `schema/result.schema.json`.
  Unsupported protocol majors are rejected, unknown context fields
  are ignored for forward compatibility, and unknown result fields
  warn without hiding required-field errors. The protected check
  runs plugins trusted from the base, and authors exercise a
  plugin directory locally with `aw-swe plugin test <dir>`.
- Added `aw-swe check --changed <base> [--head <head>] [--json]`, which
  checks the Python files changed between two commits. The built-in
  `SUP-001` rule blocks broad suppressions (such as a bare `# noqa`)
  added or changed in the diff, and a required native Ruff `0.11.13`
  run over the changed files (`F401` and `RUF100`) reports unused
  imports and stale suppressions alongside it. The command exits with
  code `0` when the change passes, `1` when a finding blocks it, and
  `2` when it cannot complete (for example when the pinned Ruff is
  missing or a different version is on `PATH`) or is invoked
  incorrectly.
- Added the opt-in `aw-swe check --changed <base-oid> --head
  <head-oid> --protected-inputs [--protected-review-stdin] [--json]`
  mode. Both OIDs must be full commit OIDs supplied by the caller;
  the rule bindings and Ruff pin are read at the base and the
  ordinary checks run over the head snapshot with those values,
  while each changed protected input (workflows, pins, rule
  catalogs, policy/scope/exception state, plugin trees) is reported
  as a `CFG-001 policy-changed` finding under a required
  `cfg-001:protected-inputs` run. A matched independent review
  record read from stdin leaves the finding as advisory; an
  unapproved change blocks, unreadable review bytes are incomplete
  (exit `2`), and with no changed Python files no Ruff run is
  reported. Approval never waives findings under the base bindings,
  and the shipped hosted gate job is unchanged.
- Added the opt-in Python floor inside protected-inputs mode: a
  `[python_floor]` declaration in the base `.swe/policy.toml`, with
  Pyright and pytest pins from the base `tools/python-floor.lock`,
  adds required import-cycle (`DEP-001`), Ruff format, strict
  Pyright typed-gate, static text-collection, and stage-to-CI
  mapping (`TST-006`) legs to the one merged verdict, and binds the
  stale inline `# noqa: F401` form from the shared Ruff run as
  `SUP-003`. Unsupported collection scope and unloadable floor
  bindings exit `2` without hiding measured findings; checks whose
  base declares no floor behave exactly as before.
- Added the active `DEP-002` declared-edge rule
  (`check:dependency/edge-policy`, CI required/error) and this
  repository's Cargo-only `[edge_policy.cargo]` dogfood topology in
  `.swe/policy.toml`. In protected-inputs mode, a base
  `[edge_policy]` declaration adds one required run per declared
  graph and blocks explicitly denied or unlisted direct edges
  (Python imports or Cargo path dependencies) at their declaration,
  with the topology and catalog binding read at the base only. The
  full doctor profile now routes thirteen active records; the default
  profile is unchanged and still replays only its five records.
- Added the opt-in change-hygiene rules inside protected-inputs
  mode: a `[change_hygiene]` declaration in the base
  `.swe/policy.toml` adds the per-commit added-line budget
  (`SCP-002`), declared absolute-path forms (`HYG-001`), the pinned
  Gitleaks secret scan (`HYG-002`), and denied tracked destinations
  (`HYG-004`), with the declaration, catalog bindings, and scanner
  pin read at the base only. The budget warns between 800 and 2000
  added lines per commit without blocking and blocks above 2000;
  secret findings are always redacted. Without the declaration the
  protected check is unchanged and acquires no scanner, and the
  default doctor profile still replays only its five records.
- Added the opt-in `DOC-005` registered-schema rule
  (`check:schema/description`, hard, CI required/error) inside
  protected-inputs mode: a `[schema_description]` declaration in the
  base `.swe/policy.toml` registers exact `.json` paths whose required
  fields must carry a non-empty description in the head artifact,
  including nested fields reached through `$defs`. Each registered
  path runs as one required `doc-005:schema-description` run read from
  the head tree; a required field without a non-blank same-node
  description blocks (`1`), while a missing, unreadable, malformed, or
  out-of-profile artifact or an unloadable base binding stays
  incomplete (`2`). Without the declaration there is no run or
  finding, no exporter or candidate code is run, and the full doctor
  profile now routes fourteen active records while the default
  profile still replays only its five records.
- Added `cargo xtask release-check change-hygiene`, a standalone
  suite that builds `aw-swe` and runs it in protected-inputs mode
  (and through `doctor --coverage` where a case combines the
  Python floor) over real fixture commits whose base declares the
  shared tracked hygiene policy. It proves the budget bands at
  every edge, the declared absolute-path forms and deployment
  allows, both pinned secret detectors over inert canaries that
  exist only inside scratch heads (findings always redacted),
  denied tracked destinations, base-only trust under head
  tampering, an unreachable scanner as an incomplete check, and
  the same pairs under Git SHA-256. It exits with code `0` only
  when every case ran and matched, with code `1` on evidence
  mismatch, and with code `2` when a case could not be built or
  run, including an unprovisioned pinned tool at preflight.
- Added `aw-swe doctor --coverage --changed <base> [--head <head>]
  [--json]`, which runs the protected check over one pair and
  reports Python coverage per axis (`DEP-001`, `TST-006`,
  `SUP-003`): each row shows requested versus covered targets,
  and an axis whose binding, extraction, or observed run is
  missing is reported as a gap (exit `2`), never as covered by a
  passing native tool alone. The default `doctor` profile is
  unchanged: it still replays only the five default-verifier
  records and never acquires Python floor tools.
- Added the `DEP-001`, `TST-006`, and `SUP-003` records to the
  shipped rule catalog (thirteen records in `docs/rules.md` with
  `DEP-002` and the change-hygiene rules), binding the Python floor
  import-cycle, stage-mapping, and stale-suppression checks the
  protected check already runs.
- Added `cargo xtask release-check protected-inputs`, a standalone
  suite that builds `aw-swe` and runs it in protected-inputs mode
  over real SHA-1 and SHA-256 fixture commits. Each head changes
  exactly one protected input beside the tracked clean or
  suppressed sample, review records arrive only through the
  harness-held stdin channel, and the counter-proof Ruff serves
  as a second base pin. It exits with code `0` only when every
  case ran and matched, with code `1` on evidence mismatch, and
  with code `2` when a case could not be built or run, including
  an unset `AW_SWE_TEST_WRONG_RUFF`.
- Added `cargo xtask release-check python-floor`, a standalone suite
  that builds `aw-swe` and runs it in protected-inputs mode and
  through `doctor --coverage` over real fixture commits whose base
  declares the Python floor. The tracked `DEP-001`, `TST-006`, and
  `SUP-003` fixture overlays (with the tracked `SUP-001` cases)
  prove the import-cycle, stage-mapping and text-collection,
  stale-suppression, format, and typed legs against base-bound
  pins and declarations; deliberately broken tool environments
  stay incomplete without hiding measured findings, and an
  unprovisioned pinned Pyright or Python interpreter fails the
  suite preflight (exit `2`) instead of skipping cases.
- Added `cargo xtask release-check edge-policy`, a standalone suite
  that builds `aw-swe` and runs it in protected-inputs mode and
  through `doctor --coverage` over real fixture commits. The
  tracked `DEP-002` Python fixtures merged onto the Python floor
  fixture policy prove the denied and allowed import neighbors,
  base-bound topology against a widening head policy, and an
  unreadable import graph as an incomplete required run; a
  scratch copy of this workspace's own tracked manifests under
  the real dogfood declaration proves the denied and allowed
  dependency neighbors and an unchanged graph. An unprovisioned
  pinned Pyright or Python interpreter fails the suite preflight
  (exit `2`) instead of skipping cases.
- Added `cargo xtask release-check pilot`, which builds `aw-swe` from
  the checkout and verifies the tracked `SUP-001` pilot cases from
  real commits against direct native Ruff runs. It exits with code
  `0` only when every case ran and matched.
- Added `aw-swe doctor --exceptions <file> --exceptions-ref <ref>`,
  which validates exception grants in a caller-chosen snapshot as
  data only: grant shape, active-rule/approval/target references,
  and expiry are checked per record (`invalid-grant-shape`,
  `invalid-grant-reference`, `stale-grant`, exit `1`), valid data
  earns a `grant-data-valid` note, and an unresolvable snapshot
  exits `2`. Doctor now also replays the new active `SUP-002`
  grant-data rule from its red/green fixtures. Valid grant data is
  never a disposition: it does not accept the grant, suppress a
  finding, or change `check` results or counters.
- Added the active `CFG-002` pin rule and the single Ruff pin in
  `tools/ruff.lock`, which the adapter reads as `RUFF_VERSION`. The
  existing required Ruff run is now attributed to `CFG-002`: when
  the Ruff first on `PATH` probes as a different version, the
  report carries a `CFG-002` finding naming the expected and
  observed versions, the run stays required but not completed with
  no native exit or findings, and the check exits `2` with no
  fallback to a later Ruff; a missing Ruff still exits `2` without
  claiming a mismatch. Doctor replays the pin fixtures through the
  same check path with explicit `PATH` entries, using the real
  wrong-version Ruff from `AW_SWE_TEST_WRONG_RUFF` for the red
  side, and exits `2` when that replay prerequisite is missing.
- Added the active `DEP-004` advisory file-budget ratchet: `check`
  now compares the physical line counts of changed regular text
  files between the resolved base and head commits (new files at
  800 or more lines, files crossing to 800 or more, and files
  already over the cap that grow all produce a visible `DEP-004`
  advisory finding, labelled as over the 1500-line hard cap in
  its evidence when applicable) and records an optional
  `file-budget` run for it. Advisory findings never block a check
  on their own: a check exits `0` with an advisory finding when
  every required run completed clean, still exits `1` for a
  non-advisory blocker or native diagnostic, and still exits `2`
  when a required run is incomplete. Doctor replays the
  `DEP-004` fixtures through the same comparison, materializing
  each side's `oversize.txt` from its tracked `budget.lines`
  count in the scratch repository.
- Added `cargo xtask release-check pilot-policy`, which builds
  `aw-swe` and verifies the grant-data, Ruff-pin, and file-budget
  policy cases from real fixture commits, asserts the exact
  five-record active catalog and byte-matching generated rule
  docs, and distinguishes evidence mismatches (exit `1`) from
  cases that could not be built or run (exit `2`).
- Added `cargo xtask release-check r1`, which runs the `pilot`,
  `scope-registry`, and `pilot-policy` suites in that order over a
  single `aw-swe` build. It exits with code `0` only when every
  group ran and matched, with code `1` when evidence mismatched,
  and with code `2` when a case could not be built or run,
  including a missing wrong-version Ruff counter-proof.
- Added `cargo xtask release-check r2`, which runs the `pilot`,
  `scope-registry`, `pilot-policy`, `protected-inputs`,
  `python-floor`, `edge-policy`, `change-hygiene`, and
  `schema-description` groups in that order, each exactly once,
  over a single `aw-swe` build with the tools probed once at
  preflight. It exits with code `0` only when all eight groups
  ran and matched, with code `1` when evidence mismatched, and
  with code `2` when preflight, the build, or a case that could
  not be built or run failed, including a missing pinned tool or
  wrong-version Ruff counter-proof.
- Added the `aw-swe-gate` GitHub Actions workflow, which runs
  formatting, Clippy, and `cargo xtask release-check r1` on pull
  requests targeting `main` and on pushes to `main`, installing
  the pinned Rust toolchain and both pinned Ruff versions
  (production and counter-proof) with no secrets required. Since
  R1.S5 the job is enabled as a required status check on `main`:
  pull requests cannot merge while it is failing or pending. The
  requirement covers only this job's verdict, not protected inputs.
- Added the opt-in Rust floor inside protected-inputs mode: a
  `[rust_floor]` declaration in the base `.swe/policy.toml`, bound
  together with the base `rust-toolchain.toml` pin, adds required
  toolchain, metadata, format, Clippy, Cargo test collection,
  declared-graph import-cycle (`DEP-001`), and broad-suppression
  (`SUP-001`) legs to the one merged verdict, with the declared
  feature profile and stage mapping read at the base only. Format
  drift, a blocking diagnostic, a measured zero collection, a new
  cycle, or a broad suppression exits `1`; a metadata failure, a
  pin or missing-component problem, or an unreadable required
  collection exits `2` without hiding measured findings. Cargo
  test collection requires a single package at the repository
  root: the collected package must be the sole workspace member
  with its manifest at the root `Cargo.toml`; a multi-package
  workspace reports the collection as a required-incomplete
  gap (exit `2`), never a pass. A base
  that declares no `[rust_floor]` gets no Rust legs, and
  `aw-swe doctor --coverage` now reports one row per declared
  language under the shared rule ids: a missing Rust binding,
  extraction, or run gaps only the Rust rows (doctor exit `2`),
  never borrowed from a passing Python row or native tool.
- Added `cargo xtask release-check rust-floor`, a standalone
  suite that builds `aw-swe` and runs it in protected-inputs
  mode and through `doctor --coverage` over real fixture commits
  whose base declares both floors, each language on its own
  workflow path. The tracked `fixtures/rust-floor/` package
  proves the cycle, collection, mapping, suppression, format,
  Clippy, metadata, and pin legs against base-bound declarations
  and pins, a head-side declaration gaining no Rust legs, and the
  two-language doctor matrix. It needs the Python floor suite's
  tools plus the Rust toolchain pinned by this checkout's
  `rust-toolchain.toml` with its rustfmt and Clippy components;
  an unresolvable pinned toolchain fails the suite preflight
  (exit `2`) instead of skipping cases.
- Added the opt-in seam narrowing for declared use cases: a scope
  manifest may carry `--uc <slug>` (`aw-swe scope init`), and the
  candidate is then also judged against the approved
  `.swe/seams/<uc>.toml` read at the approved scope ref
  (`SCP-004`), over the same changed-path set as the scope check
  with both ends of a rename or copy judged. An excluded path
  skips the seam leg only (the scope check still judges it), a
  denied path blocks even inside the seam's allow globs, and any
  other path outside allow blocks with a finding naming the path
  and seam file. With no `uc` there is no seam leg, no finding,
  and no counter; with a `uc` but no readable approved seam the
  required seam run is incomplete (`no-seam`, exit `2`) rather
  than a pass. Opening the approved seam beyond the seam at the
  manifest base takes a reasoned extension in the approved
  manifest whose own paths cover the opening, and a granted
  opening is recorded as the `seam-widened` counter; an
  extension for other paths grants nothing, tightening needs
  no reason, and a candidate's own seam copy grants nothing. `aw-swe scope seam derive --uc <slug> --from
  <base>..<head>` drafts a seam from a reference diff (fewer
  than three files in a directory stay exact, three or more
  collapse to `dir/**`, endpoint OIDs recorded as
  `derived_from`); the draft is created new only and grants no
  approval until an approver tightens and commits it into an
  approved snapshot.
- Added `cargo xtask release-check seam`, a standalone suite
  that builds `aw-swe` and runs seam derivation, the approved
  seam leg over independent candidate heads (deny, exclude,
  rename/copy ends, missing seam, no use case, self-widening,
  reasoned and unreasoned widening), and two-language
  `doctor --coverage` over the shared floor base with each
  language on its own workflow path. It needs the Rust floor
  suite's tools; a missing tool or pinned toolchain fails the
  suite preflight (exit `2`) instead of skipping cases.
- Added `cargo xtask release-check r3`, the ten-group aggregate
  that runs the eight `r2` groups in order followed by
  `rust-floor` and `seam`, each exactly once over one shared
  preflight, build, and scratch root with a namespace per group
  and failures attributed to their group. It needs everything
  `r2` needs plus the pinned Rust toolchain validated at
  preflight, exits `0` only when every group ran and matched,
  `1` on evidence mismatch, and `2` on preflight, build, or
  unbuildable-case failure, with infrastructure failure
  outranking mismatch. The `r2` aggregate keeps its eight-group
  scope and does not require the Rust toolchain.

### Fixed

- Fixed `doctor --coverage` stage attribution so an empty Java
  collection no longer gaps a correctly covered Python stage row
  when both floors share a workflow path (or the Python stage
  lists no paths); the Java row still gaps on its own empty
  collection, and a Python stage that truly collects zero still
  gaps its own row.
- Fixed the same `doctor --coverage` stage attribution for an
  empty Rust collection, which shares the Python empty-stage
  message shape and workflow stamp: it no longer gaps a
  correctly covered Python stage row under a shared workflow
  path (or an empty Python stage path list), while the Rust
  row still gaps on its own empty collection and a Python
  stage that truly collects zero still gaps its own row.
