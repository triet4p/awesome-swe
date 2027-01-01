# Guide: worked examples and trust guidance

This guide holds the worked examples and trust guidance per lane
that used to live in the top-level README. It is the prose
companion to the generated [CLI reference](cli.md): pick a lane
by intent there, then take its exact flags and exit codes from
the generated help text, not from memory.

For building from source and internal tooling, see
[development](development.md). For the short entry point, see
the [README](../README.md).

Upgrading: install the new binary, then re-run
`aw-swe skills install` so the skills marker
(`~/.agents/skills/.aw-swe-skills.json`) records the new bundle
version. Files the previous bundle listed but the new one no
longer lists are not deleted automatically; remove legacy files
by hand after checking the new marker inventory (see
*Skills install* below).

## Install (recommended: `install.ps1`)

On Windows x64, install `aw-swe` 1.0.4 with the PowerShell installer
from the release page. It downloads the pinned portable zip and its
`.sha256`, verifies the checksum before extracting anything, and
runs the staged binary once as a smoke check before changing anything.

```powershell
Invoke-WebRequest https://github.com/triet4p/awesome-swe/releases/download/v1.0.4/install.ps1 -OutFile install.ps1
.\install.ps1
aw-swe --help
```

Defaults: `-Version 1.0.4`; install directory
`%LOCALAPPDATA%\Programs\aw-swe` (`aw-swe.exe` at its root);
the directory appended once to your user `PATH`
(`HKCU:\Environment`); an `aw-swe` function block in your profile.

The profile block sits between `# >>> aw-swe >>>` and
`# <<< aw-swe <<<` markers. Re-running replaces it, never
duplicates it, and leaves an already-correct `PATH` value
untouched, so a second run changes nothing.

Overrides: `-InstallDir`, `-BaseUrl` (an http(s) or `file://` URL,
or a local directory holding the zip and checksum, for pre-release
testing), `-ProfilePath`, and `-PathKey`. `-WhatIf` prints the plan
and changes nothing. Afterwards open a new terminal, or run `. $PROFILE`.

If the checksum does not match, or the staged binary fails its
smoke check, the installer exits non-zero before touching the
install directory, `PATH`, or profile.

To uninstall, delete the install directory, remove it from the
user `PATH`, and delete the marker block from your profile. The
portable zip alternative and the developer build path are in the
[README](../README.md) and [development](development.md).

## Command-line binary (`aw-swe check`)

The workspace builds the `aw-swe` binary from the `swe-cli` package:

```powershell
cargo build --package swe-cli --bin aw-swe
cargo run --quiet --package swe-cli --bin aw-swe -- check --changed <base> --json
```

For the full command index — every lane's exact flags and exit
codes, generated from the binary's own `--help` output — see the
[CLI reference](cli.md).

Choosing a lane comes before choosing flags. Pick the lane by
intent — verifying a change, creating or judging against an
approved scope, drafting a seam, linting a catalog, reporting
metrics, testing a plugin, or installing a skills bundle or
reporting its drift — then take that lane's exact spelling and
exit codes from the [CLI reference](cli.md); do not
reconstruct them from memory or borrow them from another lane.
This guide keeps the worked examples and trust guidance per
lane rather than repeating the index. An agent about to run the
binary should follow the [CLI router skill](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-cli/SKILL.md)
first: it routes by intent to one domain skill covering choosing the base/head pair (including the
protected-inputs pair, where both ends are full commit OIDs,
bindings are read at the base, and the head cannot relax its own
gate), keeping a derived seam draft distinct from an approved
seam, and preserving the findings, diagnostics, and `runs[]` of
a JSON report instead of reducing a result to its exit code.
Exit codes are defined per lane in the reference: a completed
check that blocks (`1`) is a result to report, not a tool
failure, and an incomplete result (`2`) is never cured by
dropping a required run or input.

Exact field tables for the files you write or read are not copied
into this guide: they live in the
[aw-swe-schema skill](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/SKILL.md),
whose reference map names one reference per surface. Each lane
below points at its reference; for `check` that is
[check-report.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/check-report.md).

Usage: `aw-swe check --changed <base> [--head <head>] [--json]`. Run it
from inside the Git repository you want to check. `--changed <base>` is
a required commit ref and `--head <head>` defaults to `HEAD`. Both refs
are resolved to commits and the two trees are compared directly; there
is no implicit merge-base, so pass the ref you want as the base if you
need merge-base semantics. Only committed history between the two
commits is checked — staged, unstaged, and untracked worktree changes
are not included.

The check covers the regular Python files changed between the two
commits. The built-in pilot rule `SUP-001` (`rules/SUP-001.toml`)
blocks broad Python lint suppressions added or changed in the diff: a
bare `# noqa` with no rule codes, wildcard forms such as
`# noqa: ALL`, and file-wide forms including `# ruff: noqa` and
`# flake8: noqa`. Its message asks you to remove the underlying cause
or narrow the suppression to specific rule codes on that line. A
suppression that names specific codes, such as `# noqa: F401`, is not
blocked by `SUP-001` itself.

Once a lintable snapshot exists, the required Ruff run always
executes, even when `SUP-001` already found blockers. It runs the
Ruff first on `PATH` over the head version of the changed Python
files with `--select F401,RUF100`, targeting Python 3.10 and
isolated from repository configuration, so an unused import or a
suppression that Ruff itself rejects as stale is reported as a
native finding alongside any `SUP-001` finding. The version in
`tools/ruff.lock` (or `[tools.ruff] version` in `aw-swe.lock`
when a lock is present at the base) is a **minimum**, not an
exact pin: the probed Ruff must be at least that version
(`>=`), and a newer Ruff on `PATH` — such as the version a
repository declares through uv — satisfies it and runs the
check, with the observed newer version recorded on the run. One
narrow exception keeps the isolated selection honest: a
`RUF100` finding whose non-enabled codes are in fact enabled by
the repository's own Ruff config at the base (`ruff.toml`,
`.ruff.toml`, or `pyproject.toml` `[tool.ruff]` `lint.select` /
`extend-select`) is dropped as a false positive of the
isolation, because under the repository config that `noqa`
directive is live; the floor selection itself never changes.
Nothing outside the changed Python files is
linted, and `check` does not modify the checked worktree. The one
required Ruff run is attributed to the `CFG-002` pin rule: its
evaluation is counted in the `CFG-002` counter row (`--json`
counters), fired exactly when a version mismatch is observed.
When the Ruff first on `PATH` probes below the minimum version, the
check adds a `CFG-002` finding naming the expected minimum and
observed versions, reports the run as `version_mismatch` with no
native exit and no native findings, and exits `2` — a satisfying Ruff
later on `PATH` is never used as a fallback. When no Ruff is on
`PATH` at all, the run is `missing_tool`, no pin finding fires,
and the exit is still `2`.

The same check also applies the advisory file-budget ratchet
`DEP-004` (`rules/DEP-004.toml`) to the two resolved commits. It
compares physical line counts (LF and CRLF endings count the
same, a final line without a terminator counts, and an empty file
is zero lines) of the regular UTF-8 blobs without NUL bytes that
the diff reports; deletions, symlinks, gitlinks, and binary or
non-UTF-8 blobs are skipped, and unchanged files are never
re-read. A new or copied file fires at 800 or more lines, an
existing file fires when it crosses to 800 or more or grows
while already at or over that size, and a rename is measured
against its source path; a file over 1500 lines is labelled as
over the hard cap in the finding message, but the severity stays
advisory either way. An advisory `DEP-004` finding is visible in
the report and its counter row, yet it never blocks a check on
its own: the verdict stays `0` when every required run completed
clean, `1` when a non-advisory finding or a native blocker is
present, and `2` when a required run is incomplete, so an
advisory finding never masks either. The budget itself runs as
an optional `file-budget` run; a blob that cannot be read is
reported there as a failed optional run with a warning, without
changing the verdict. As before, a change with no changed Python
files stays incomplete (`2`) rather than passing on budget
evidence alone.

### Protected inputs: `check --protected-inputs`

For a change whose gate inputs must not be changed by the change
itself, add `--protected-inputs`:

```powershell
aw-swe check --changed <base-oid> --head <head-oid> --protected-inputs [--protected-review-stdin] [--json]
```

It requires `--head`, and both OIDs must be full commit OIDs (40 hex
digits in a SHA-1 repository, 64 in a SHA-256 one) supplied by a
trusted caller. Refs, short OIDs, a defaulted `HEAD`, a merge-base,
and worktree contents are never substituted; an unresolvable OID
exits `2`. Without the flag, `check` behaves exactly as before.

In this mode the effective rule bindings (`SUP-001`, `CFG-002`,
`DEP-004`, `SCP-001`) and the pinned Ruff version are read from the
base commit tree, and the ordinary checks run over the head snapshot
with those base values: a rule or pin changed in the head has no
effect on its own check. A binding or pin that is missing or invalid
at the base exits `2`; the head, the worktree, and the copies
embedded in the binary are never fallbacks. When
`--scope-task`/`--scope-ref` are also given, the scope evaluation
keeps its existing contract and uses the scope binding from the base.

The delta between the two commit trees is classified against the
protected inputs: workflows and local actions
(`.github/workflows/`, `.github/actions/`), Cargo bootstrap and
resolution inputs (`.cargo/config[.toml]`, `Cargo.toml`,
`xtask/Cargo.toml`, `crates/*/Cargo.toml`, `Cargo.lock`,
`rust-toolchain[.toml]`), the Ruff pins (`tools/ruff.lock`,
`tools/ruff-fixture.lock`), the rule catalogs (`rules/`,
`.swe/rules/`), policy and scope state (`.swe/policy.toml`,
`.swe/baseline.json`, `.swe/scope/`), exceptions
(`.swe/exceptions.toml`), plugin trees (`.swe/plugins/`,
`plugins/`), the catalog lock (`aw-swe.lock`), and the declared
gates manifest (`gates.toml`). Each changed protected path produces one `CFG-001`
finding at `1:1` whose message starts with `policy-changed`, and one
required `cfg-001:protected-inputs` run records the targets:
unapproved, the finding is an `error` and blocks; approved (below),
it remains visible as an `advisory` finding and does not itself
block.

When the base tree declares plugins under `.swe/plugins/<name>/`
(`plugin.toml`), this mode also runs them: each plugin's manifest,
rule records, and code are the base bytes, materialized outside
the candidate tree, and executed under its declared timeout with
the changed files matching its `applies` patterns. Findings merge
into the report under `local/<name>/<ID>` rule ids with the
severity from the base rule record binding — a plugin cannot lower
its own severity, choose its scope, or report rules it did not
declare. Invalid output, an undeclared rule, a missing required
run, or a timeout exits `2` while findings already measured stay
in the report. Plugin code present only at head or in the
worktree is never executed, and changing a plugin still reports
`CFG-001`. With no plugin at the base the check is unchanged.

Pass `--protected-review-stdin` to have the check read one JSON
review record from standard input. The flag without
`--protected-inputs` is a usage error (`2`); without the flag,
nothing is read from stdin and no approval is searched for in the
repository. The trusted caller — which has already verified that
the reviewer may approve for this repository and that `review_id`
names a real review — supplies:

```json
{
  "schema_version": 1,
  "base": "<full base OID>",
  "head": "<full head OID>",
  "paths": ["<changed protected path>", "..."],
  "review_id": "...",
  "reviewer": "...",
  "disposition": "approved"
}
```

The record approves only when every field is present,
`disposition` is exactly `approved`, `review_id` and `reviewer` are
non-empty, and the base, head, and path set match this check's pair
and changed protected paths exactly. A missing, stale, partial,
duplicated, pending, or rejected record leaves the `error` finding;
bytes that cannot be read or parsed as a JSON object instead make
the check incomplete (exit `2`, with the channel reason recorded) —
the two outcomes are never conflated. A review record committed in
the head, PR text, and exception-grant approvals never count.
Approval covers only the `CFG-001` findings: findings produced
under the base bindings, such as `SUP-001` or a pinned-Ruff
mismatch, still block or leave the check incomplete exactly as
usual, so exit `2` outranks `1`, which outranks `0`.

When the head changes no Python files, protected mode reports no
Ruff run at all — only the `CFG-001` run (and scope, when requested)
decides the verdict — instead of the plain check's “no changed
Python files” incompleteness. Workflow and plugin bytes from the
head are never executed.

A `[python_floor]` subsection in the base `.swe/policy.toml` opts
the same protected check into the Python floor; without it, the
mode above is unchanged and needs no Python tooling beyond Ruff.
The declaration (import root, type root, one stage with exact
paths, and a workflow/job/step triple), the Pyright and pytest
pins in the base `tools/python-floor.lock`, and the workflow text
are bound at the base only — head or worktree copies never enable
or relax the floor, and changing them is still a `CFG-001` finding.
With the floor bound, the verdict merges one required run per leg:
new import cycles (`DEP-001`) over both trees, read-only Ruff
format drift over the changed Python files, a strict Pyright gate
over the declared type root at head, static pytest text
collection over the declared stage paths, and the stage-to-CI
mapping (`TST-006`) against the base workflow. A declared stage
path that needs candidate import (any `.py` module) is an
unsupported gap: the check is incomplete (`2`) while findings
already measured, such as a new cycle or a `SUP-001` blocker, stay
in the same report. The shared Ruff lint run also binds the stale
suppression form `Ruff × base pin × inline # noqa: F401` as
`SUP-003`, re-stamping that one native `RUF100` diagnostic instead
of counting it twice; other stale forms keep their native finding
and are listed as unsupported on the run. Runs record what they
were asked to check (`requested`) separately from what they
covered (`targets`), with gaps under `unsupported`. A declared but
malformed or unloadable floor binding (policy shape, pin lock, or
workflow read) is incomplete (`2`) with the reason recorded.

A `[rust_floor]` subsection in the base `.swe/policy.toml` opts the
same protected check into the Rust floor, independently of the
Python floor: graph roots for the declared Rust module graph, one
workflow/job/step stage, an explicit Cargo feature list (empty
means Cargo's defaults), and an optional target triple, bound at
the base only together with the base `rust-toolchain.toml` pin.
With the floor bound, the verdict merges one required run per
leg — the pinned toolchain (`CFG-002`), `cargo metadata` over the
declared profile, read-only `cargo fmt --check` drift, Clippy and
rustc diagnostics (only error-level diagnostics block), Cargo test
collection over the declared features (`TST-006`, where a
completed zero is a finding, never an incomplete run), new import
cycles over the declared graph (`DEP-001`, judged from the
declared module graph, not the Cargo package graph), broad Rust
suppressions on changed lines (`SUP-001`), and the stage-to-CI
mapping against the base workflow. Native commands run offline
over a snapshot materialized from the head commit, never the
worktree, and only on this protected path; format drift, a
blocking diagnostic, a measured zero, a new cycle, or a broad
suppression blocks (`1`), while a metadata failure, a pin or
missing-component problem, or an unreadable required collection
is incomplete (`2`) with measured findings kept. Cargo test
collection requires that single-root scope: it runs only when
the collected package is the sole workspace member and its
manifest is `Cargo.toml` at the repository root. A
multi-package workspace, or any other layout without that
single root package, reports the collection leg as a
required-incomplete gap (incomplete, `2`) — never a pass —
while other measured findings stay in the report. A base that
declares no `[rust_floor]` gets no Rust legs — Rust files in the
diff never enable the floor by themselves, and a head-side
declaration is only a `CFG-001` policy change.

A `[java_floor]` subsection in the base `.swe/policy.toml` opts the
same protected check into the Java floor, independently of the
Python and Rust floors; without it there are no Java legs and
no Java tooling is acquired. The declaration names the Maven
project directory (`""` is the repository root) and its
profiles, the one pin lock `tools/java-floor.lock`, one
workflow/job/step stage, the graph topology (source roots and
named slices over exact packages), and the stage id. The
declaration, the pin lock, the workflow text, and the four
catalog bindings (`CFG-002`, `DEP-001`, `TST-006`, `SUP-001`)
are bound at the base only: a head-side declaration, pin,
workflow, or catalog edit gains nothing and is a `CFG-001`
protected-input change. With the floor bound, the verdict
merges one required run per leg — the pinned JDK/Maven
toolchain probe (`CFG-002`, with a missing tool and a version
mismatch kept distinct), new package/slice import cycles
(`DEP-001`; an unchanged legacy cycle and a new edge that
closes no cycle pass, while incomplete extraction is a gap,
never a clean graph), broad `@SuppressWarnings` forms on
changed lines (`SUP-001` for `"all"`, bare, and wildcard
forms; a specific lint name and annotation-like text in
comments or strings pass), actual Maven Surefire collection
for each affected module over the declared profiles
(`TST-006`; a completed zero-executed collection and a
collection with failing tests are measured findings, while a
failed or unobservable collection is incomplete (`2`), never
a zero), and the stage-to-CI mapping against the base
workflow, matched as declared job/step identity only — the
workflow shell is never executed. Scope follows the declared
Maven project model: changed paths map to modules (with
required upstream reactor modules installed offline first on
multi-module projects), and runs record the requested
`module:<dir>` / `profile:<name>` tokens separately from the
units actually covered. The pins name exact executables and
exact plugin artifacts (google-java-format, Error Prone,
Surefire) that must already exist in the default Maven local
repository; resolution never downloads and never falls back
to another tool when the pinned one is missing or mismatched.
Native Maven runs execute offline over a snapshot
materialized from the head commit, never the worktree, with
`JAVA_HOME` set to the probed JDK — but the pin, offline
mode, and scratch snapshot are not a sandbox: Surefire runs
candidate test code, so only enable the floor where that
execution is trusted, as with any protected CI check.

A `[cpp_floor]` subsection in the base `.swe/policy.toml` opts the
same protected check into the C++ floor, independently of the
Python, Rust, and Java floors; without it there are no C++
legs and no C++ tooling is acquired. The declaration names
the CMake project directory (`""` is the repository root)
and its build recipe, the one pin lock
`tools/cpp-floor.lock`, the trusted clang-format style and
clang-tidy config paths, one workflow/job/step stage, the
build units and the directories each owns, and the stage id.
The declaration, the pin lock, the workflow text, the
recipe, and the style/tidy configs are bound at the base
only: a head-side declaration, pin, workflow, recipe, or
config edit gains nothing and is a `CFG-001`
protected-input change. With the floor bound, the verdict
merges one required run per leg — the pinned
Clang/CMake/Ninja toolchain probe (`CFG-002`, with a missing
tool and a version mismatch kept distinct), new
direct-include cycles over the declared units (`DEP-001`,
judged from Clang include resolution in each unit's compile
context, never from a flattened dependency list; an
unchanged cycle and a new edge that closes no cycle pass,
while a missing, stale, or partial compilation database is
a gap, never a clean graph), broad `NOLINT` forms on
changed lines (`SUP-001`; a named-check form and
directive-like text inside a string literal pass),
clang-format drift in check-only mode, compiler and
clang-tidy diagnostics under the measured compile context
(never rewriting a file), and fresh CTest collection
listing for each affected unit/configuration (`TST-006`; a
completed zero is a finding, while an unconfigurable or
unobservable collection is incomplete (`2`), never a zero —
listing never runs test bodies), plus the stage-to-CI
mapping against the base workflow, matched as declared
job/step identity only — the workflow shell is never
executed. Scope follows the declared units: a changed
header pulls in every unit that owns its directory and the
unchanged translation units that include it, and runs
record the requested `unit:`/`config:` tokens separately
from the translation units and units actually covered. The
pins name exact executables that must already be
provisioned through `LLVM_HOME`, `CMAKE_HOME`, and
`NINJA_HOME` (or found on `PATH`); resolution never
downloads and never falls back to another tool when the
pinned one is missing or mismatched, and a missing or
mismatched tool is a required gap (`2`) that keeps findings
already measured. Native configure and build runs execute
offline over a snapshot materialized from the head commit,
never the worktree, in a scratch build tree — but the pin,
offline mode, and scratch snapshot are not a sandbox:
generating build files can execute declared build logic, so
only enable the floor where that execution is trusted, as
with any protected CI check.

A `[edge_policy]` subsection in the base `.swe/policy.toml` opts the
same protected check into declared-edge topology (`DEP-002`,
`rules/DEP-002.toml`): `[edge_policy.python]` (with an `import_root`)
and/or `[edge_policy.cargo]` each declare boundaries and directed
allow/deny pairs, and each declared graph adds one required
`edge-policy/python` or `edge-policy/cargo` run. Every direct edge
present at head in a declared graph is judged against the base
topology — an explicit deny wins, an edge with no allow pair is
denied (including inside one boundary), and a denied node pair fires
once at its earliest declaration — while graphs the base does not
declare are not judged and a graph that cannot be read or classified
stays incomplete (`2`). The topology and the active hard, CI-required
`DEP-002` binding are read at the base only, and approved
protected-input review never waives a `DEP-002` finding. This
repository dogfoods the rule with a Cargo-only declaration in its own
`.swe/policy.toml`: every workspace member manifest is classified,
and only the architectural edges between members are allowed; no
Python edge graph or Python floor is opted in here.

A `[change_hygiene]` subsection in the base `.swe/policy.toml` opts the
same protected check into change hygiene (`SCP-002`, `HYG-001`, `HYG-002`,
`HYG-004` in `rules/`): the per-commit added-line budget (clean up to 800
added text lines per commit against its first parent, a non-blocking
advisory finding from 801 to 2000, and a blocking error finding naming
the commit above 2000), absolute-path forms with exact deployment
allows, a Gitleaks secret scan pinned in the base `tools/gitleaks.lock`
over the declared secret scope, and denied tracked destinations with
exact shipped paths. The declaration, the four catalog bindings, and
the scanner pin are read at the base only; approved protected-input
review never waives a hygiene finding, secret findings carry only the
detector, path, and span with the matched text redacted, and a declared
scope with no scan target reports no scanner run. Without the
subsection the check is unchanged and no scanner is acquired; a declared
but unloadable binding stays incomplete (`2`) while findings already
measured remain in the report.

A `[schema_description]` subsection in the base `.swe/policy.toml` opts
the same protected check into required-field descriptions on registered
schema exports (`DOC-005`, `rules/DOC-005.toml`):

```toml
[schema_description]
paths = ["schemas/outbound.schema.json"]
```

`paths` is required, non-empty, and duplicate-free; each entry is one
exact repo-relative POSIX `.json` path, case-sensitive, with no globs,
`\`, `:`, or empty, `.` or `..` segments, and the subsection may sit
beside `[python_floor]` in the same policy file. The declaration and
the active hard, CI-required, error-severity `DOC-005` binding
(`check:schema/description`) are read at the base only: head or
worktree copies never opt a path in or relax the binding, and approved
protected-input review covers only `CFG-001`, never a `DOC-005`
finding. Each registered path adds one required
`doc-005:schema-description` run: the artifact is read as a regular
blob from the head — changed or not — and judged as a JSON Schema, so
at every reached schema node (including nodes under optional parents,
`items`/`prefixItems`, `allOf`/`anyOf`/`oneOf`, and internal `#`
JSON-Pointer `$ref`s into `$defs`) each name in `required` must have a
same-node `properties` schema whose `description` is a string with
non-whitespace characters; each required field without one is one
`DOC-005` error naming its JSON Pointer, and the completed run covers
the path. Optional fields and unregistered paths are not judged, and
with no subsection there is no `DOC-005` run or finding. A missing,
non-regular, malformed, or out-of-profile artifact, or an unloadable
base declaration or binding, leaves the run failed with its requested
path and reason recorded, covers no target, and exits `2` without
hiding findings from other completed paths. No exporter, candidate
code, or native tool is probed for this analysis, and a present
description claims nothing about prose quality, export freshness, or
schema validity beyond the traversed profile.

By default the report is plain text: the verdict, the resolved base
and head commits, each finding (`path:line:column`, severity, rule,
message), and each tool run (status, whether it is required, its
rules and targets, and its version and native exit code when observed).
With `--json` it prints one JSON object with `verdict`, `base`, `head`,
`findings[]`, and `runs[]` instead. Invalid usage prints a diagnostic
and the usage line to stderr, writes no report, and exits with code 2.

Exit statuses:

- `0` — pass: every required run completed and nothing blocked the change. Advisory findings (such as a `DEP-004` file-budget crossing) may be present and reported; on their own they never block.
- `1` — blocked: every required run completed, but a non-advisory finding blocks the change (a `SUP-001` finding, a `DOC-005` registered-schema finding, and/or a native Ruff diagnostic such as `F401` or `RUF100`). Any advisory findings present are still reported alongside it.
- `2` — incomplete: the check could not complete, for example because Ruff is missing or is not `0.11.13`, a ref cannot be resolved, no changed Python files were found, or the snapshot could not be read. The report records the reason and never reports a pass, and incompleteness outranks both blockers and advisory findings (which stay visible in the report). Invalid usage also exits `2`, as described above.

### Using check in your repo: vendor the catalog first

A repository that has never committed `rules/` cannot run a
protected check: the bindings are read at the base commit, and
there is nothing there to read. Vendor the records embedded
in the binary you run, commit them, and only then check
against a base at or after that commit. For a Go repository
the `git`-trigger records are the worked example:

```
aw-swe catalog init --trigger git
git add rules/ aw-swe.lock
git commit -m "Vendor aw-swe catalog records"
aw-swe check --changed <base> --head <head> --protected-inputs
```

`<base>` must name a commit at or after the vendoring commit.
A base from before it still reports the missing records and
exits `2`: bindings are never borrowed from the binary's
embedded catalog at check time, and vendoring does not rewrite
history — old bases stay exactly as incomplete as they were.

A subset smaller than the whole catalog is a valid starting
point because a protected check requires a record at the base
only when its check actually runs for the checked pair: a
Go-only change never needs the Python records. The converse
also holds. Add the first Python files and the check stays
incomplete until the records it now applies are vendored and
committed, so a later base carries them:

```
aw-swe catalog init --only SUP-001,CFG-002
```

That command writes `rules/*.toml` plus `aw-swe.lock` (on a
conflict-free run; see the adopt-lock flow below). It does not
bring the `doctor` replay fixtures: copy those by hand from
the upstream source repository where you run `doctor` replay.
The lock records the minimum Ruff version (`>=`), so once a lock is
committed at the base there is no hand copy of the legacy
`tools/ruff.lock` pin to maintain; a base with no lock still
reads that legacy file exactly as before.

Re-running `catalog init` reports files already identical to
the embedded record as unchanged and keeps a hand-edited file
as a conflict (exit `1`) unless `--force` overwrites it; it
never deletes a file and never creates a commit. The report
fields, both output forms, and exit codes are pinned in
[catalog-report.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/catalog-report.md).

### Adopt the lock: `aw-swe.lock`

Adopting the lock is a three-step flow, tied together by commits:

1. **`catalog init` writes the lock.** A conflict-free run writes
   `aw-swe.lock` beside `rules/`: the binary version, the number
   of vendored files, a sha256 digest of the length-framed
   inventory (each `rules/<name>.toml` path and its raw contents,
   in path-byte order), and the embedded minimum Ruff version. A
   run reporting conflicts writes no lock — an existing lock is
   left untouched and the report says `lock: not updated` — and a
   differing existing lock conflicts under the same `--force`
   rule as a differing vendored file. Commit `rules/` and
   `aw-swe.lock` together.
2. **`doctor` verifies the lock.** `aw-swe doctor --json` reports
   a structured `lock` result for the snapshot it judges:
   `matched`, `mismatch`, `invalid`, or `not_pinned` (no lock in
   the snapshot), with expected/actual digests and mismatch/
   invalid diagnostic codes `lock-mismatch` / `lock-invalid`.
   `not_pinned` changes no exit code; the other two non-matched
   statuses are errors.
3. **`check` reports the lock.** A protected check whose base
   carries a lock recomputes the catalog digest from the base's
   committed blobs and takes the expected Ruff version only from
   the lock — never from `tools/ruff.lock` — recording a `lock`
   section in the report. A malformed or version-less lock at the
   base is incomplete (exit `2`) naming `aw-swe.lock`; there is
   no silent fallback. A base with no lock produces no `lock`
   section and keeps the legacy `tools/ruff.lock` behavior
   byte-for-byte. Editing the lock in a change is protected
   drift (`CFG-001`), like other gate inputs.

The format, digest definition, authority rules, and status
meanings are pinned in
[aw-swe-lock.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/aw-swe-lock.md).

### Declared gates (opt-in): `check --protected-inputs --gates`

A repository can declare the commands that count as its gates —
typecheck, tests, lint — in `gates.toml` at the base commit, and
`check` can run them for you instead of an operator copying
results by hand:

```powershell
aw-swe check --changed <base-oid> --head <head-oid> --protected-inputs --gates --json
```

This is strictly opt-in. Without `--gates` nothing runs and the
report has no `gates` section; `--gates` without
`--protected-inputs` is a usage error (exit `2`). The manifest is
read at the base (never head or worktree), and editing
`gates.toml` in a change is protected drift. Each gate is a
direct `argv` array (never a shell), runs once in a clean
materialized copy of the head snapshot with the snapshot root as
its working directory, resolves its program through `PATH`
excluding the snapshot (a candidate-planted `./tool` never
runs), inherits only the environment variable *names* its `env`
list allows (plus a filtered `PATH` for resolution), and is
bounded in time (`timeout_secs`, default 300, hard ceiling 600)
and in captured output (64 KiB retained per stream). A timeout
kills the whole process tree. Raw output never enters the
report — only a digest of the minimally scrubbed output (snapshot
paths replaced by `<root>`, CR normalized) — so two runs of one
gate report the same `output_sha256` while raw markers stay out.
A gate that lists a Ruff version mismatch against the lock at
the base is incomplete before it runs.

Outcomes use the check verdict codes: a gate exiting `1` outside
its `expect_exit` list is `failed` and blocks (exit `1`); a
missing, hanging, unspawnable, or otherwise unclassifiable gate
is `incomplete` and makes the whole check exit `2`, naming the
gate — incompleteness outranks blockers, but measured findings
are never hidden. Fields, execution semantics, scrubbing, and
the exit-classification table are pinned in
[gates-manifest.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/gates-manifest.md).

> **Trust warning.** The base declares *which* commands run, but
> the head supplies the code under test, so gates execute
> candidate-influenced code. Run `--gates` only on an isolated,
> disposable runner with no credentials and no network access.
> The runner injects no secrets; a gate gets only its declared
> environment allowlist. Treat a green gate run as evidence
> about the checked snapshot on that runner, not as a sandbox
> guarantee.

### Wide ranges and a late catalog: the diagnostic close-out

A protected check over a wide range `B..H` exits `2` when the
catalog (or lock) only entered history partway through: bases
before the vendoring commit have no `rules/` to read, and
vendoring does not rewrite history. There is **no segmented
verdict feature**: `check` does not split a range, rebase it, or
combine two verdicts into one, and nothing in this section
should be read as claiming otherwise.

The documented close-out for that shape is a manual, diagnostic
procedure, used when the wide-range report must be explained
rather than re-judged:

1. **Independently approve a commit `C`** — the first commit at
   or after the catalog/lock vendoring that a trusted caller
   accepts as the starting point. `C` is approved by the caller;
   it is never derived automatically. In particular, never
   auto-derive `C` by scanning candidate-controlled history for
   "the first commit carrying a catalog": history the candidate
   controls cannot create a trusted anchor, because the
   bindings and policy read at that base would then be
   candidate-selected executable policy.
2. **Run a separate diagnostic check on `(C..H)`**, exactly as a
   normal protected pair:
   `aw-swe check --changed <C> --head <H> --protected-inputs`
   (with `--gates` only at the caller's opt-in). Its verdict
   judges only that pair.
3. **Cite both reports, plus a prose entry for the pre-catalog segment.**
   Keep the original `B..H` report untouched with its exit-`2`
   verdict, cite the `(C..H)` report as the diagnostic, and
   attach one prose close-out entry named `BASE_PRE_CATALOG`
   covering the segment `(B,C]`: a short human-written note in
   the close-out record stating that range predates the catalog
   at its base, which commits it spans, and that it was not
   measured by either report. `BASE_PRE_CATALOG` is prose in
   the close-out record, not a report field or a flag.

The original `B..H` verdict does not change: if it exited `2`,
it stays `2` in the record, with the diagnostic explaining —
not replacing — why. A close-out that needs a single passing
verdict over the whole range needs the range rebuilt on a base
that already carries the catalog, not a segmented combination
of partial reports.

### Plugin author test: `aw-swe plugin test <dir>`

`aw-swe plugin test <dir>` exercises one plugin directory locally,
for the author of a protocol-1 plugin:

```
aw-swe plugin test path/to/my-plugin
```

It runs the code in `<dir>` directly, with your own permissions:
only ever point it at a directory you trust. That trust is
explicit and local — the protected check above never executes a
working-tree plugin, and a directory that passes this test earns
no trust there until it is committed under `.swe/plugins/` and
read from the base tree. The test never modifies `<dir>`; the
plugin and every scenario run from copies in scratch storage.

Scenarios come from the declared rules. A rule record with
complete `fixtures` paths contributes a green turn (the green
tree, an empty changed set) and a red turn (the red tree, with
the green-to-red diff as the changed set); the rule under test
must not fire on its green tree, while the red tree is a
changed-set and coverage exercise — the test does not require a
red finding. A plugin whose rules declare no complete fixtures
runs one turn over an empty tree. The host offers the files
matching the manifest `applies` patterns (with language, size,
hash, and Python imports computed host-side); the context has no
base/head commits (`base` is empty). Every scenario runs twice
from a fresh copy and the two results must match (findings and
runs compared order-insensitively; stderr is log only).

Validation is the same host adjudication the protected check
uses: malformed output, an undeclared rule, a missing or
incomplete run, a coverage mismatch, duplicate declared rule
ids (`plugin-id-collision`), or exceeding the manifest
`timeout_ms` fails the test, and every declared active rule must
complete in every turn. The fixture tree is snapshotted around
each run: any file the plugin creates, modifies, or deletes
there — a generated cache inside the fixture counts — is
rejected with a `writes-file` diagnostic. This is not a sandbox:
I/O anywhere outside the fixture tree is neither observed nor
blocked, and network access is not restricted. Symlinks and
other non-regular files inside the plugin or fixture trees are
rejected, and `.git`/`__pycache__` directories in the plugin
directory are skipped.

Exit status is `0` when every scenario passes, `1` when the
plugin fails an author check (invalid or missing output,
undeclared or duplicate rule, timeout, nondeterminism, fixture
write, or a green-fixture finding), and `2` when the test itself cannot run
(usage error, a missing or invalid directory, manifest, rule
record, or command, an unreadable fixture tree, or a spawn
failure such as a missing interpreter). The sample plugin is a
ready-made passing example: `aw-swe plugin test plugins/acme-tools`.
Schema references for plugin authors:
[plugin-manifest.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/plugin-manifest.md),
[rule-record.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/rule-record.md),
[plugin-context.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/plugin-context.md), and
[plugin-result.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/plugin-result.md),
plus the JSON schemas `schema/context.schema.json` and
`schema/result.schema.json` and the worked example `plugins/acme-tools`.

Version 1 has this one plugin subcommand only — there is no
`plugin init`, `plugin schema`, `plugin doctor`, or `plugin run`
yet — and no catalog-wide collision report; duplicate rule
declarations inside the tested plugin are rejected as above.

### Skills install: `aw-swe skills install [--source <dir>]`

`aw-swe skills install` installs a skills bundle into
`~/.agents/skills` (the home directory is resolved from `HOME`,
then `USERPROFILE`). Without `--source` it installs the default
bundle embedded in the binary — the eight folder skills in
`skills/` (`aw-swe-cli`, `aw-swe-check`, `aw-swe-scope`,
`aw-swe-receipt`, `aw-swe-schema`, `aw-swe-catalog`,
`aw-swe-plugin`, `aw-swe-skills-distribution`, twenty-eight
files including twenty references) at the binary's own
version — with no source tree
and no network access needed. Upgrading a home that carries
the previous payload: the new bundle overwrites its own listed
paths but does not delete legacy files it no longer lists, so
remove those by hand after checking the new marker inventory:

```
aw-swe skills install
```

With `--source <dir>` it installs only that explicit local
bundle instead:

```
aw-swe skills install --source path/to/bundle
```

`<dir>` is a bundle directory: it holds `bundle.json` naming a
`version` and the `files` inventory (bundle-relative paths), plus
the listed payload files. Every listed path must be relative,
must not escape the bundle through `..` or a symlink, and must
not reuse the reserved names `bundle.json` or
`.aw-swe-skills.json`; the install re-checks each path against
the destination as it writes. The payload files are written
first and `~/.agents/skills/.aw-swe-skills.json` last, recording
the bundle's own version and the SHA-256 of each installed file.
A missing, malformed, or escaping source fails with a diagnostic
and exit `2`: nothing is installed, no marker is written, and
there is no fallback to another source. Files already in the
skills directory that are not part of the bundle are left
untouched and never become managed skills. An explicit
`--source` is used exactly as given and never falls back to the
embedded default: a missing or invalid explicit source fails
without installing the default instead. The explicit source
must be a local directory in this build — a URL source is
refused rather than fetched. Exit status is `0` when the bundle was
installed and `2` when it was not (usage error, invalid source,
unresolvable home, or a write failure). The bundle/marker fields
(`bundle.json`, the `.aw-swe-skills.json` marker) are specified in
[skills-marker.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/skills-marker.md).

### Skills status: `aw-swe skills status`

`aw-swe skills status` judges the installed skills directory
against the marker the last install left at
`~/.agents/skills/.aw-swe-skills.json` (the home directory is
resolved from `HOME`, then `USERPROFILE`, as for install):

```
aw-swe skills status
```

Status reports the marker's bundle version and rehashes every
marker-listed file, classifying each path as matched, edited,
or missing. Only marker-listed paths are judged: files in the
skills directory that the marker does not record — a user's own
notes or a stale file a reinstall did not delete — are outside
the drift scope and never make a clean install look drifted. A
missing file is reported by path and is distinct from clean. A
missing or invalid marker (malformed JSON, a blank version, an
empty or unsorted inventory, an escaping or non-normalized
path, or a malformed digest) is reported as such and is never
reported clean. Status never writes, installs, or rewrites
the marker: a payload left newer than the marker by an
interrupted install reports drift for that path instead of
being repaired. Exit status is `0` when every marker-listed
file matches, `1` when the check ran and found drift or a
missing/invalid marker (the reported paths are the finding;
this is the status command's own code, not a suite code), and
`2` on a usage error or an unresolvable home directory. The
marker fields status judges are specified in
[skills-marker.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/skills-marker.md).

### Scope seam: narrowing a task to its use case (`SCP-004`)

The scope manifest and seam fields are specified in
[scope-manifest.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/scope-manifest.md)
and [seam.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/seam.md).

A scope manifest may declare a use case with `--uc <slug>` on
`aw-swe scope init`. Only then does the seam rule `SCP-004`
(`rules/SCP-004.toml`) apply, on top of the wide scope check: the
candidate must also stay inside that use case's seam,
`.swe/seams/<uc>.toml`. With no `uc` there is no seam leg at all
(no run, no finding, no counter) and the scope check behaves
exactly as before; declaring a `uc` never widens the scope.

Authority comes only from the approved snapshot. Both the
manifest and the seam are read at the caller-supplied approved
scope ref (`--scope-ref`), never from the candidate head or the
worktree, and the `uc` itself is taken from the approved
manifest. A candidate that edits its own copy of the seam (or
writes a reason there) grants itself nothing: the approved seam
still judges it.

The seam leg runs over the same changed-path set as the scope
check — both ends of a rename or copy, deletions included. Per
path, in order: a path matching an `exclude` glob is not judged
by the seam (other checks, including the scope check, still
judge it normally); a path matching a `deny` glob always blocks,
even when an `allow` glob also matches; any other path matching
no `allow` glob blocks. Each blocked path yields one `SCP-004`
finding naming the path and the seam file, under a required
`seam:<uc>` run with its own `SCP-004` counter row. A declared
`uc` whose seam is missing or unreadable at the approved ref is
required-incomplete (`no-seam` / `invalid-seam` on the seam run),
never a pass and never a silently disabled leg.

Opening the seam beyond the seam recorded at the manifest base
(a new `allow` or `exclude` glob no baseline glob covers, or a
baseline `deny` glob dropped) is a widening: it takes effect
only when the approved manifest carries a reasoned `extension`
record whose own paths cover that opening, and a granted
widening is recorded as the `seam-widened` counter. An extension
for other paths grants nothing; tightening the seam needs no
reason, and a reason recorded only in the candidate grants
nothing.

`aw-swe scope seam derive --uc <slug> --from <base>..<head>`
drafts a seam from an exact two-dot reference diff: directories
touched by fewer than three files stay exact, three or more
collapse to `dir/**`, and `derived_from` records the endpoint
commit OIDs. The draft is created new only — never overwritten —
and a range that is empty or does not resolve writes nothing and
exits `2`. Derivation grants no approval and activates nothing:
an approver tightens the draft and commits it into an approved
snapshot before it can judge any candidate, and deriving never
changes the `uc`, the scope, or any approval state.

Exit codes for `aw-swe scope check` follow the check contract:
`0` when every required run completed and nothing blocked (the
seam run completed included), `1` when a completed check measured
a blocker such as an `SCP-004` finding, and `2` when a required
run is incomplete — a missing seam included — which outranks
blockers; while incomplete, no seam findings are reported.

### Receipt freeze: `aw-swe receipt capture` / `verify`

The context, receipt, and review-record fields are specified in
[receipt-context.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/receipt-context.md),
[receipt.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/receipt.md), and
[review-records.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/review-records.md).

`receipt capture` freezes the delta between an approved base commit
and one observed view of the repository as a versioned JSON receipt
with a domain-separated candidate digest: in-scope inventory entries
(add/modify/delete tombstones carrying base and candidate mode +
SHA-256) are kept separate from out-of-scope foreign delta, which is
listed distinctly and never absorbed into the candidate. In the
worktree view, a new file matching `.gitignore` is still captured
when the approved scope covers it; ignored out-of-scope files are
never treated as delta.
`receipt verify` re-checks a frozen receipt under a fresh
caller-supplied context: the receipt must match its own digest, bind
field by field to the context (attempt, base, expected tip, scope
commit and manifest digest, foreign allowance), and match a
recaptured view entry by entry. With `--phase review` it
additionally binds machine evidence and one reviewer record to
the same candidate digest: the context names the criteria, the
required evidence runs, and the expected reviewer and assessment;
each evidence record binds its candidate digest and the exact
report bytes (portable pointer plus SHA-256) stored under the
caller-assigned artifact root; the reviewer record binds the
candidate digest, the caller criterion set, the digest of the
exact evidence set reviewed, and a pass disposition. The
machine verdict and the reviewer disposition are reported as
separate fields — machine evidence never creates a reviewer
record, and a reviewer pass never erases a machine blocker or
incomplete result.

```text
aw-swe receipt capture --context <approved-context.json> --view worktree|index|head [--head <oid>]
aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase candidate
aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase review [--evidence <file> ...] [--review <file>] [--artifact-root <dir>]
aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase pre-checkpoint [--review <file>] [--artifact-root <dir>]
aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase post-checkpoint [--review <file>] [--artifact-root <dir>] [--protected-report <file>]
```

The context is supplied by the caller independently and carries the
work/attempt/repo identity, the expected base, target ref, and tip,
the approved scope commit whose manifest is read (never the
candidate's copy), and any declared foreign paths. Expected values
are never taken from the receipt itself, so a stale receipt replayed
into a new context is a mismatch, not a pass. The three views hash
different bytes and are never conflated: `--view worktree` hashes raw
worktree bytes, `--view index` hashes the staged blob objects
actually in the index, and `--view head` hashes blobs in a head
tree. Staging normalization therefore shows up as different bytes,
not as an equivalent path. Both commands are read-only: no clean
filter runs, the index file is never refreshed or rewritten, and no
ref moves. Keep the context and receipt files outside the worktree
(or ignored), or they appear as foreign delta themselves. Declared
foreign delta is reported distinctly and must match its frozen
record; undeclared or forbidden delta fails
verification even when it was already present at freeze time. The
candidate, review, and checkpoint phases are implemented. The
`pre-checkpoint` phase reconciles the staged view against the
frozen candidate and requires declared foreign staging to stay
preserved in the index; the `post-checkpoint` phase reconciles
the target ref tip, the linear parent chain from the base
through the frozen head, each operator commit against its
assigned partition (or the derived single commit when the
context declares no partitions), the cumulative tree delta
against the candidate, and the leftover staged delta, which
must be exactly the declared foreign staging. Preservation
binds the staged foreign record frozen from the index at
capture time, independent of the candidate capture view, so
a worktree-only foreign change is never reported as lost
staging. The verifier
only observes checkpoint commits made outside it and certifies
no operator grant. When the context requires a protected
report, only report bytes hashing to the caller-declared
digest whose base/head pair matches the exact observed pair
with a pass verdict are accepted; a report for another head,
tampered bytes, or a missing head is never a pass.
Reports are verified by digest under the caller-assigned artifact
root regardless of checkout location, and no machine path enters
any digest; a self-declared `authority` claim inside a record is
outside both record schemas and is rejected, never believed.
Exit codes: capture `0` receipt printed, `2` incomplete; verify `0`
pass, `1` mismatch (digest, context binding, byte/mode/status drift,
missing or unexpected paths, undeclared or changed foreign delta, a
moved HEAD or tip, wrong parent, extra or missing commit,
partition violation, lost foreign staging, a protected report
for another pair or with tampered bytes, report or
evidence-set digest mismatch, criterion, reviewer, assessment
or candidate binding mismatch, a machine blocker, or
a non-pass reviewer disposition), `2` incomplete (missing
required evidence, reviewer record, or operator expectation,
a missing checkpoint head or protected report, a protected
report without a declared digest, missing or unreadable
report, unreadable inputs, or an unrecapturable view).

For new assignments started from the first-party workflow entry
(now maintained in CAS), receipt capture/verify is the canonical
freeze and verification carrier across the candidate, evidence,
review, and checkpoint phases; the reviewer and the checkpoint
operator keep their own records and dispositions, and a receipt
never manufactures them. The candidate manifest is a
fallback/rollback carrier only, invoked when receipt
capture/verify is incomplete or unproven and then only with a
fresh review and snapshot on the current candidate — a PASS is
never grandfathered onto changed bytes. The approved scope
manifest read at the scope commit remains a canonical input the
receipt binds. See the rollback recipe carried with the
workflow pack, now maintained in CAS
([triet4p/coding-agent-stacks#1](https://github.com/triet4p/coding-agent-stacks/pull/1)).
This cutover changes the repository entry point only; it does
not install into or rewrite a live home.

### Audit metrics: `aw-swe audit --metrics`

The audit report fields are specified in
[audit-report.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/audit-report.md).

Usage: `aw-swe audit --metrics --changed <base> [--head <head>] [--scope-task <task> --scope-ref <approved-oid>] [--json]`.
Run it from inside the Git repository being measured. `--changed`
is required; `--head` defaults to `HEAD`. Boundaries and
bindings are read at the base commit only and graphs are built
from the head tree, exactly as the declared-edge facts behind
`DEP-002` are bound. The optional scope pair reads the use case
and its approved seam at the approved commit, never from the
candidate, and the resolved `--changed` base must match the
approved manifest base.

`audit --metrics` is report-only. It adds no finding, no
counter, and no verdict to any `check` or `doctor` report, it
is never called by them, and it changes none of their outcomes:
the same `check` input produces the same verdict, findings,
rows, and counters with or without an audit in between. There
is no threshold and no gate — metric values never decide the
exit code. Audit exits `0` whenever metrics are reported,
whether observed or undefined, and `2` only for a usage error
or input that cannot be resolved (repository, base, head, or
an explicitly requested approved scope manifest).

Units, per graph kind (Python and Cargo are always both
reported): `ca` is the number of distinct source nodes outside
a declared boundary with a direct edge into it, `ce` is the
number of distinct target nodes outside the boundary that its
nodes directly depend on, `fan_in` is the same count as `ca`
under its other common name, and instability
`I = Ce/(Ca+Ce)` is a unitless ratio in `[0, 1]`. Edges inside
one boundary count for neither side, and repeated declarations
of one directed node pair count once. File fan-out is the
number of distinct direct target nodes declared from one
source file (internal targets included), reported as a
histogram over files and a top-20 ranking by fan-out
descending, then file path ascending.

The change surface counts distinct paths the resolved
`base..head` diff actually touches — both ends of a rename or
copy and deletions included, duplicates once — never the
approved globs themselves. Each touched path is partitioned by
the approved seam, in `exclude`, then `deny`, then `allow`
order, into the reported `inside_seam`, `denied`, `outside_seam`,
and `excluded` counts, alongside the entry count and the
per-kind counts.

A metric whose facts are missing is reported `undefined` with
its reason, never as a fabricated `0` — that is distinct from
an observed zero inside an observed report. Coupling is
`undefined` when the base declares no boundary for that graph,
when the graph cannot be built completely, or when a node
cannot be classified into the declared boundaries; instability
alone is `undefined` when `Ca + Ce` is zero. The change
surface is `undefined` when no scope is requested or the
manifest declares no use case, when the use case has no
approved seam, or when the diff is not resolved. A repository
that declares no boundary or use case therefore reports
`undefined` metrics and needs nothing more for its floor to
stay green — audit is never a dependency of `check`, `doctor`,
or any required aggregate.

### Read-only discovery preview: `aw-swe preview --root <dir>`

Preview answers "what is in this repo, which sources govern, and
which rules are selected, skipped, undetermined, or missing facts"
without changing the repo, home, hooks, CI, or the gate that is
already running. It reads only the exact `--root` authorized by
the caller; no parent repository is discovered.

```powershell
aw-swe preview --root <dir> --json
aw-swe preview --root <dir> --base <full-base-oid> --head <full-head-oid>
```

`--base` and `--head` must be a complete pair of full commit OIDs
(40 or 64 hex digits). A ref, short form, or `--head` alone is
rejected with exit `2`; no implicit base is derived from head,
and head is only a proposal, never an approval. Local mode (no
pair) reads the selected directory as a reference inventory and
cannot grant a protected gate.

Text and JSON describe the same explanation. `--json` prints one
versioned report object (`aw-swe-preview/1`, specified in
`schema/preview-v1.schema.json`) to stdout; diagnostics go to
stderr. Exit `0` means a preview report was emitted — never a
`check` pass, blocked/incomplete verdict, covered evidence, or
approval. Exit `2` means required input was missing or invalid
and no report was emitted. The report carries only filtered
metadata (paths, OIDs, provenance locators, states, reasons,
limits), never file contents or raw tool diagnostics.

Field tables and the version/unknown-field contract for the
preview report live in
[preview-report.md](../skills/aw-swe-schema/references/preview-report.md).

#### Diagnosing preview states and taking the first recovery step

Every inventory row in text and JSON carries `next_step` (text prints
`next_step: none` when the JSON value is an empty string). Read that
line under the rule first; it names the missing fact, source, or
approval to fix. Exit `0` still only means a preview was emitted,
never that a rule is satisfied or a gate passed.

| State or diagnostic | What it means | First recovery action |
|---|---|---|
| `gap` | A required binding, pin, floor, or stage-mapping fact is missing or invalid at the approved base; the emptiness is not proven and the rule is not satisfied. | Follow the row's `next_step`: supply or repair the binding/pin/floor at the approved base (for example through the approved `aw-swe catalog init` route, never by changing a local file to lower an obligation), then rerun `aw-swe preview --root <dir> --base <full-base-oid> --head <full-head-oid>`. |
| `undetermined` | Facts are insufficient (`missing_data`, unresolved full OIDs, unreadable changed content), or the record is draft / has a version mismatch; this is distinct from `skipped_not_applicable`, which is a grounded non-activation. | Follow the row's `next_step`: rerun with a complete pair of full commit OIDs in a readable repo, or resolve the draft/version mismatch. Do not read `undetermined` as "not applicable" or as a pass. |
| `conflicts` (and `rejected_proposals`) | Two or more same-authority sources compete, or an invalid proposal was rejected; there is no winner and preview never picks the first or merges catalogs. | Read the competing locators in `conflicts`/`rejected_proposals` and the row's `next_step`; remove or reconcile the competing sources through the project's approval process, then rerun preview. Do not weaken a protected input to make the conflict disappear. |
| `profile_state: invalid` | `.swe/config.toml` is present but misdeclared (unknown key, duplicate, wrong type, bad token, malformed TOML, or unreadable/non-UTF-8 bytes); it is never downgraded to "omitted". | Read `profile_diagnostic` (also listed under `undetermined`) for the locator, key, expected shape, sanitized observed kind, and action; correct that key and rerun preview. `default_profile_in_use` stays `balanced` and `suggested_profile` stays a discovery suggestion — intent grants no automation or authority. |
| `profile_state: suggested` | No valid `profile` is declared locally; `suggested_profile` and `suggested_profile_reason` explain the discovery-derived suggestion, while `default_profile_in_use` remains the existing default. | If the suggestion fits, you can stop there; if not, declare an accepted `profile` in `.swe/config.toml` per `skills/aw-swe-schema/references/preview-report.md` and rerun preview. |
| `mixed package inventory unavailable` | `--root` is not a readable Git worktree root, so package discovery could not run; the diagnostic appears in `undetermined` (and in row reasons with a matching `next_step`), and `suggested_profile_reason` says the detected package count is unavailable. An empty `mixed_packages` here means unknown, not zero. | Follow the row's `next_step`: authorize a readable Git worktree root containing the manifests (for example run `git init` in an approved directory) and rerun `aw-swe preview --root <dir>`; never read the empty list as proof that no packages exist. |

`mixed_packages` lists detected package roots even in local mode, so a
mixed repository is visible before any full OID pair is supplied when
`--root` is a Git worktree; if package discovery could not run,
`undetermined` names that uncertainty explicitly and an empty
`mixed_packages` is not a zero-package claim. A `.swe/config.toml`
changed at head stays a non-effective proposal in `profile_proposals`;
it never replaces the local state or lowers obligations for the checked
pair.

### Headless shadow plan: `aw-swe plan --root <dir> --boundary <name>`

`plan` forms the pre-execution obligation and action ledger at one
caller-owned `--boundary` (`read_only`, `trigger`, `deadline`, or
`handoff`) over the exact `--root` authorized by the caller. It consumes
typed authority and selection facts from the bound base revision; head
is a proposal, never approval. A complete pair of full lowercase commit
OIDs binds `--base` and `--head` to real Git commits; a ref, short form,
uppercase OID, or unpaired value is rejected with exit `2`.

```powershell
aw-swe plan --root <dir> --boundary handoff --json
aw-swe plan --root <dir> --base <full-base-oid> --head <full-head-oid> --boundary deadline
```

Default plan formation spawns no verifier, tool probe, plugin, or model
(read-only Git plumbing is used to resolve the bound commits). Text and
JSON describe the same `aw-swe-plan/1` report
(`schema/plan-v1.schema.json`): `plan` always holds the pre-run
obligations, actions, gaps, and `required_complete`, while `actual` is
absent. Unknown fields are rejected everywhere except inside
`extensions`, whose keys v1 consumers ignore; an unrecognized major
version is rejected before any field is interpreted. Exit `0` means a
plan was formed or read — never a code pass, coverage claim, or
approval.

`--execute` is opt-in and is a **request only, never a grant**. It
requires a bound `--base`/`--head` pair plus a caller-owned
`--runner-spec <file>` stored outside `--root`:

```powershell
aw-swe plan --root <dir> --base <full-base-oid> --head <full-head-oid> `
  --boundary handoff --execute --runner-spec <caller-runner.json> --json
```

The spec declares `aw-swe-plan-runner/1`, the exact boundary/base/head,
an absolute caller-owned tool executable and optional SHA-256 digest,
distinct `native` and `external` permissions (`model: false`), optional
caller `scopes` (each keyed by `rule_id` or `obligation_index` with
verifier, tool version, granularity, and exact targets), an optional
`batch` of `dirty_paths` for a `handoff` boundary, and optional absolute
scratch. The spec path, executable, tool root, and scratch must all
resolve outside `--root`; candidate `PATH` and cwd are never used. A
spec or executable inside the candidate head, a mismatched binding, a
digest mismatch, or a required plan gap refuses execution with zero
verifier spawns. Native discovery must resolve to the exact absolute
`runner.executable` (or its declared digest); another `ruff` in the
same directory is refused with `digest_mismatch`.

An optional caller-owned `external` grant in the spec carries trusted
contract bytes (`contracts[].contract_path` and SHA-256 `digest`) and a
permitted invocation list (`permitted[].executable`, `executable_digest`,
and `base_oid`) outside `--root`; it requires
`permissions.external: true`. Rules named in `declared_rules` bind to
the `external` lane and reach `external::admit`/`run` only when the
contract and executable digests match; without that grant the lane
refuses with `permission_not_granted` and zero spawns.

Each required action's lane is checked against the
matching permission at admission before any spawn: a native-only grant
never executes external work. Execution invokes the internal predicate
measurements, native admission and bounded native tool runs, and
external admission and bounded external runs over the bound candidate;
`actual` rows and discharge come only from those measured observations,
never from caller-echoed rows. A `handoff` boundary requires the caller
batch to satisfy its snapshot identity; without it the plan reports a
handoff gap and never runs. Only allowlisted filtered metadata enters
`actual`; runner stderr and free-form strings are never reflected into
the report or diagnostics.

Execution status distinguishes `pass`, `blocked`, and `incomplete` on
the exact boundary, with `authority: execution_shadow_only` — never
review, integration, or merge authority. A `blocked` status reports a
measured finding on a complete observation; an `incomplete` status
reports required actions that lack a discharged observation, including
a clean-but-undischarged required row (T04 native coverage is never
claimed by an internal predicate alone). Internal suppression
measurements use the actual changed hunks between the bound base and
head, not the whole head file; a Git content or diff extraction failure
populates unchecked `missing_targets` and reports a fixed
`bound_content_extraction_gap` reason with `incomplete` status, while a
genuine deletion-only hunk is not an extraction failure.

Exit `0` is a shadow pass,
`1` is blocked, and `2` is incomplete or a usage error. With
`--execute` alone (no caller spec), the plan is still emitted with
`actual.status: incomplete` and zero spawns.

#### Opt-in local verification state

`--verification-state <dir>` is an explicit opt-in for reusing or joining
equivalent native measurements from a caller-owned local state directory:

```powershell
aw-swe plan --root <dir> --base <full-base-oid> --head <full-head-oid> `
  --boundary deadline --execute --runner-spec <caller-runner.json> `
  --verification-state <caller-state-dir> --json
```

The flag requires `--execute` and an explicit `--runner-spec` grant (it never
substitutes for one); with plan-only it is a usage error (exit `2`). When
omitted, no state is read or written and the M3 `aw-swe-plan/1` report is
unchanged. When present, output uses the separate versioned
`aw-swe-plan-verification/1` report (`schema/plan-verification-v1.schema.json`)
so a v1 consumer never mistakes a reused or joined row for a fresh execution.
Its `provenance` entries distinguish `ran`, `reused`, `joined`, and
`miss_gap` per action, link the original run for hits and joins, and report
true invocation counts; findings, coverage, and `execution_shadow_only`
authority are preserved. A missing or changed caller grant, a mismatched
contract, or a blocked store never produces a false pass, and `preview`,
`check`, and `receipt` lanes never read this state.

**Fixtures and permissions:** use small synthetic Git fixtures with
full OIDs and a trusted runner outside the candidate head. Keep the
runner spec, scratch, tool paths, and permissions caller-owned; never
grant `model` or rely on the candidate's `PATH`, cwd, hooks, or local
config to authorize execution.

**Cold replay harness:** `fixtures/planner/replay.ps1` with
`fixtures/planner/matrix.json` and `fixtures/planner/base/` ships both in
the source tree and inside the portable ZIP. Pass an explicit `-Binary`,
a disposable `-Scratch` directory outside the fixture tree, and a
caller-owned `-RunnerSpec` profile (`aw-swe-planner-replay-runner/1`,
see `fixtures/planner/runner-profile.example.json`). The launcher builds
each Git fixture inside `-Scratch`, derives per-case runner grants from
the frozen matrix, runs `plan` and an independent cold reference in
separate cwds, and writes a per-row mismatch ledger. It needs no build
tree, `cargo`, or `PATH` lookup; see `fixtures/planner/README.md`. From an
extracted planner or verification reference ZIP, use only the extracted
`aw-swe.exe` as `-Binary` and supply a caller-owned `-RunnerSpec` profile
outside the candidate head; the ZIP carries no runner, installer, or host
configuration. Optimization is off by default: without `-VerificationState`
the launcher runs the cold matrix with zero state IO, and with it the only
state directory is `<Scratch>/verification-state`. All Git fixtures, state,
and evidence stay in `-Scratch`; the launcher never modifies a user
repository, persists configuration, or changes `PATH`. Cleanup is scoped
to deleting the state directory (or `-Scratch`) and the extraction
directory, and omitting `--execute` stops the execution shadow.

**Stop and return to the old lane:** omit `--execute` to stop the
execution shadow and keep read-only plan formation. `preview`,
`observer`, `plugin`, `check`, and `receipt` v1 keep their existing
flags, schemas, exit codes, pins, and authority; no configuration,
policy, lock, gate, or receipt needs to be changed to return to them.
Field tables and the version/unknown-field contract live in
[plan-report.md](../skills/aw-swe-schema/references/plan-report.md).

## Command-line binary (`aw-swe doctor`)

The counters input, exception grants, and policy fields are
specified in
[doctor-counters.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/doctor-counters.md),
[exceptions.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/exceptions.md), and
[policy.md](https://github.com/triet4p/awesome-swe/blob/main/skills/aw-swe-schema/references/policy.md).

Usage: `aw-swe doctor [--catalog <product-root>] [--previous-catalog <product-root>] [--counters <evaluations.json>] [--exceptions <file> --exceptions-ref <ref>] [--coverage --changed <base> [--head <head>]] [--json]`. Run it from the repository whose snapshot is being judged; `--catalog` defaults to the current directory as the product root holding `rules/` and `fixtures/`. The catalog snapshot is only read, never modified. With `--json` the report carries `diagnostics[]` and fixture `replays[]`; otherwise the same evidence prints as text. The default profile judges only the five default-verifier records (`CFG-002`, `DEP-004`, `SCP-001`, `SUP-001`, `SUP-002`) and replays their fixtures; it never acquires Python floor tools. The full profile additionally routes the three Python floor records, the edge-policy record `DEP-002`, the four change-hygiene records (`SCP-002`, `HYG-001`, `HYG-002`, `HYG-004`), and the opt-in schema-description record `DOC-005` — fourteen active records in all — without changing the default profile or its replay set; the default profile never acquires the secret scanner or judges registered schemas. With `--coverage --changed <base> [--head <head>]` (head defaults to `HEAD`), doctor instead runs the protected check over that pair and reports one coverage row per declared floor axis per language (`DEP-001`, `TST-006`, `SUP-003` for Python; `DEP-001`, `TST-006`, `SUP-001` for Rust; `DEP-001` package/slice import cycles,
`TST-006` stage/build scope, `SUP-001` source suppression for
Java; `DEP-001` include graph, `TST-006` stage/build scope,
`SUP-001` source suppression for C++): bindings are read at the base, a language the base does not declare contributes no rows, and a row is `covered` only when its binding resolves, its extraction succeeded, and an observed run completed over every requested target with nothing unsupported — otherwise the row is a `gap` with the missing evidence named, and doctor exits `2`. A Java collection that ran failing tests still covers its
stage row — the finding blocks the check, not the coverage —
while a completed collection that executed zero tests gaps
its row. A C++ collection that completes with zero measured
tests gaps only the C++ stage row, and a C++ unit the
compilation database cannot place gaps the C++ graph and
stage rows, while other languages' rows are judged on their
own runs. A native tool passing on its own never covers an axis.

The pin rule's red fixture replay needs one more prerequisite: a
real wrong-version Ruff supplied through the
`AW_SWE_TEST_WRONG_RUFF` environment variable, naming an
executable file called `ruff` (or `ruff.exe` on Windows) in its
own directory, installed the same way as the pinned Ruff but at a
different version. Replay runs the red side with that executable
first on an explicit `PATH` entry list (the pinned Ruff stays
later in that same list) and the green side with your own `PATH`
entries, through the same resolve/probe/execute path as `check`;
your session `PATH` is never mutated, and `check` itself never
reads the variable. When the variable is absent or does not name
a probed different version, doctor exits `2` with a
`pin-replay-precondition` diagnostic for `CFG-002` rather than
treating anything as a proved red fixture.

The file-budget rule `DEP-004` replays its fixtures by
materializing each tree's `oversize.txt` from its `budget.lines`
count (exactly that many `budget row` lines) in the scratch
repository; `budget.lines` itself is never committed there, and
replay judges both sides through the same snapshot comparison
and verdict merge as `check`, so a red side must show the
advisory finding without blocking and a green side must show no
finding at all.

### Exception grants are data, never a disposition

A user repository may record exception grants in `.swe/exceptions.toml` (the canonical path), one `[[grants]]` record per grant with five non-empty string fields: `rule`, `target`, `rationale`, `expiry`, and `approval`. The `approval` field is the exact path of a committed reference file in the same snapshot; doctor checks only that the path exists as a regular file there and never reads its content.

```toml
[[grants]]
rule = "SUP-001"
target = "src/sample.py"
rationale = "Why this exception exists"
expiry = "2099-12-31"
approval = "reviews/ref.md"
```

Pass `--exceptions <file>` and `--exceptions-ref <ref>` together, from the grant repository. The ref is resolved once and only regular blobs at that commit are read — never the worktree and never a default `HEAD` — so editing the grant, approval, or target in the worktree afterwards cannot change the input. `doctor` then validates the grant data against the checked catalog: the rule must name an active catalog record, the target must be an exact in-scope path to a regular file in that snapshot, the approval path must resolve there, and the grant must not be expired at one snapshot clock for the whole run (a bare date is valid through the end of its UTC day; a timestamp expires at its instant). Problems are reported per record at `grants[<index>].<field>`:

- `invalid-grant-shape` — malformed TOML, or a missing, wrongly typed, empty, or unparseable field.
- `invalid-grant-reference` — an unknown or inactive rule, a dead approval reference, a target outside the rule's scope, an invalid path (traversal, glob, or URL forms), or a symlink/gitlink where a regular file is required.
- `stale-grant` — an expired grant, or a well-formed target that no longer exists in the snapshot.

Each of those exits with code `1`. Fully valid grant data earns a `grant-data-valid` note and no error; that note is **not** a disposition — it does not accept the grant, suppress any finding, or move any counter, and the reviewer who owns disposition decides separately. An unresolvable ref, a missing or non-regular exceptions file at the ref, or either exceptions flag given without the other exits with code `2` (with the catalog diagnostics still reported). `aw-swe check` never reads exceptions at all: a grant never removes a `SUP-001` finding or increments a suppressed counter.

