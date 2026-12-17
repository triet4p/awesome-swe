# awesome-swe

## Prerequisites

Install Rustup, then set up the pinned toolchain from the repository root
(network access may be needed for this one-time setup):

```powershell
rustup toolchain install 1.100.0
rustup component add rustfmt clippy --toolchain 1.100.0
```

The pin in `rust-toolchain.toml` selects Rust `1.100.0` with the `rustfmt`
and `clippy` components. A linker and native build tools suitable for the
host platform must also be available.

### Pinned Ruff (needed to run checks)

`aw-swe check` and the pilot gate run Ruff natively, and only the
pinned Ruff version is accepted. That single pin lives in
`tools/ruff.lock`; the adapter embeds the file and exposes its
value as `RUFF_VERSION`, so the check path and the gates never
keep a second copy of the pin. Install exactly the version named
there (currently `0.11.13`) into an environment you control (for
example a Python virtual environment), and put the directory
containing the `ruff` executable (`ruff.exe` on Windows) on `PATH`
for the session. Python is only needed to install Ruff this way;
it is not used at lint time.

```powershell
python -m venv .tmp/ruff-pilot
& ./.tmp/ruff-pilot/Scripts/python.exe -m pip install "ruff==0.11.13"
$env:PATH = "$(Resolve-Path .tmp/ruff-pilot/Scripts);$env:PATH"
ruff --version
```

The last command must print `ruff 0.11.13` in the same session that
runs the check. On Unix, use the environment's `bin` directory instead
of `Scripts`, with your shell's `PATH` syntax. The virtual-environment
path above is only an example: any directory you control works, as long
as it provides `ruff` `0.11.13` on `PATH`.

If a check exits with code `2` and the report shows the Ruff run as
`missing_tool` (no executable was found on `PATH`) or
`version_mismatch` (the `ruff` first on `PATH` is not `0.11.13`), fix
the install/`PATH` and re-run rather than looking for another copy:
`aw-swe` uses the `ruff` found on `PATH`, and does not install Ruff or
fall back to a different version. Make sure the directory holding
`ruff` `0.11.13` comes before any other Ruff on `PATH`, confirm with
`ruff --version`, and re-run.

An observed version mismatch also fires the `CFG-002` pin rule
(see the check section below): the report adds a `CFG-002` finding
naming the expected pinned and observed versions, and the required
Ruff run stays incomplete. A missing Ruff never fires that
finding, because no version was observed to reject.

## Build and checks

From the repository root:

```powershell
cargo build --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked --offline
```

After the toolchain is installed, builds and tests can run offline with
`--offline`. Running `aw-swe check` or the pilot gate additionally
requires Git and the pinned Ruff above on `PATH`.

## Command-line binary (`aw-swe check`)

The workspace builds the `aw-swe` binary from the `swe-cli` package:

```powershell
cargo build --package swe-cli --bin aw-swe
cargo run --quiet --package swe-cli --bin aw-swe -- check --changed <base> --json
```

For the full command index — every lane's exact flags and exit
codes, generated from the binary's own `--help` output — see the
[CLI reference](docs/cli.md).

Choosing a lane comes before choosing flags. Pick the lane by
intent — verifying a change, creating or judging against an
approved scope, drafting a seam, linting a catalog, reporting
metrics, testing a plugin, or installing a skills bundle or
reporting its drift — then take that lane's exact spelling and
exit codes from the [CLI reference](docs/cli.md); do not
reconstruct them from memory or borrow them from another lane.
This README keeps the worked examples and trust guidance per
lane rather than repeating the index. An agent about to run the
binary should follow the [CLI skill guide](skills/aw-swe-cli.md)
first: it covers choosing the base/head pair (including the
protected-inputs pair, where both ends are full commit OIDs,
bindings are read at the base, and the head cannot relax its own
gate), keeping a derived seam draft distinct from an approved
seam, and preserving the findings, diagnostics, and `runs[]` of
a JSON report instead of reducing a result to its exit code.
Exit codes are defined per lane in the reference: a completed
check that blocks (`1`) is a result to report, not a tool
failure, and an incomplete result (`2`) is never cured by
dropping a required run or input.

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
pinned Ruff over the head version of the changed Python files with
`--select F401,RUF100`, targeting Python 3.10 and isolated from
repository configuration, so an unused import or a suppression that
Ruff itself rejects as stale is reported as a native finding alongside
any `SUP-001` finding. Nothing outside the changed Python files is
linted, and `check` does not modify the checked worktree. The one
required Ruff run is attributed to the `CFG-002` pin rule: its
evaluation is counted in the `CFG-002` counter row (`--json`
counters), fired exactly when a version mismatch is observed.
When the Ruff first on `PATH` probes as a different version, the
check adds a `CFG-002` finding naming the expected pinned and
observed versions, reports the run as `version_mismatch` with no
native exit and no native findings, and exits `2` — a pinned Ruff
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
(`.swe/exceptions.toml`), and plugin trees (`.swe/plugins/`,
`plugins/`). Each changed protected path produces one `CFG-001`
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
Version 1 has this one plugin subcommand only — there is no
`plugin init`, `plugin schema`, `plugin doctor`, or `plugin run`
yet — and no catalog-wide collision report; duplicate rule
declarations inside the tested plugin are rejected as above.

### Skills install: `aw-swe skills install [--source <dir>]`

`aw-swe skills install` installs a skills bundle into
`~/.agents/skills` (the home directory is resolved from `HOME`,
then `USERPROFILE`). Without `--source` it installs the default
bundle embedded in the binary — the six files in `skills/`
(`DEP-006.md`, `DEP-007.md`, `DOC-002.md`, `DOC-004.md`,
`TST-003.md`, `TST-005.md`) at the binary's own version — with
no source tree and no network access needed:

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
unresolvable home, or a write failure).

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
`2` on a usage error or an unresolvable home directory.

### Scope seam: narrowing a task to its use case (`SCP-004`)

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
in this repository, receipt capture/verify is the canonical
freeze and verification carrier across the candidate, evidence,
review, and checkpoint phases; the reviewer and the checkpoint
operator keep their own records and dispositions, and a receipt
never manufactures them. The candidate manifest is a
fallback/rollback carrier only, invoked when receipt
capture/verify is incomplete or unproven and then only with a
fresh review and snapshot on the current candidate — a PASS is
never grandfathered onto changed bytes. The approved scope
manifest read at the scope commit remains a canonical input the
receipt binds. See the rollback recipe in
`plugins/agent-workflow/README.md`. This cutover changes the
repository entry point only; it does not install into or rewrite
a live home.

### Audit metrics: `aw-swe audit --metrics`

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

## Command-line binary (`aw-swe doctor`)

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

## Internal tooling (`cargo xtask`)

The workspace includes an internal tooling binary, run from the repository
root through the `xtask` Cargo alias defined in `.cargo/config.toml` inside
this checkout:

```powershell
cargo xtask
cargo xtask --help
```

The alias applies inside the checkout (from the root or a subdirectory of
the repository); Cargo does not load it from outside the checkout, so run
these commands from the repository root.

With no arguments, or with exactly one `--help` argument, `cargo xtask`
prints usage to stdout, writes nothing to stderr, and exits with code 0.

`cargo xtask release-check pilot` runs the pilot suite. It builds
`aw-swe` from this checkout, creates real commits in a scratch
repository from the tracked `fixtures/SUP-001/` cases, runs
`aw-swe check` on each case, and compares every report against a
direct native Ruff invocation on the same commits. It exits with code
`0` only when every case ran and matched; a failed case, a missing
precondition such as Git or the pinned Ruff, or another infrastructure
failure exits non-zero and is reported, never skipped. Run it from the
repository root with the pinned Ruff on `PATH`:

```powershell
cargo xtask release-check pilot
```

`cargo xtask release-check pilot-policy` runs the policy suite. It
builds `aw-swe` from this checkout, checks that the shipped catalog
holds exactly the fourteen active records (the five default-profile
records, the three Python floor records, the edge-policy
record, the four change-hygiene records, and the opt-in
schema-description record) and that `docs/rules.md` byte-matches a fresh render, and
runs the real binary over real commits built from the tracked
`SUP-002`, `CFG-002`, and `DEP-004`
fixtures: grant shape, reference, and expiry as data only; the
pinned Ruff invocation, including a wrong-version Ruff first on
`PATH` and a missing Ruff; and the file-budget ratchet, where an
advisory finding stays visible without blocking. Every case asserts
the exit code and the JSON evidence (findings, runs, diagnostics,
replays, and counters); a CLI case that exits with its expected
negative code is a passing case, not a suite failure. The suite
exits with code `0` only when every assertion matched, with code
`1` when evidence mismatched (for example a drifted generated docs
file, a mutated fixture that no longer proves its rule, or a
consumer payload with the wrong exit or shape), and with code `2`
when a case could not be built or run at all (missing Git or pinned
Ruff, an unset or invalid `AW_SWE_TEST_WRONG_RUFF`, a failed build
or spawn, or a fixture that cannot be committed). Mutations run on
scratch copies only; the gate never writes into the checkout it was
given. It needs Git, the pinned Ruff first on `PATH`, and a real
wrong-version Ruff executable supplied through
`AW_SWE_TEST_WRONG_RUFF` for the pin cases:

```powershell
cargo xtask release-check pilot-policy
```

`cargo xtask release-check r1` runs the aggregate of the three
suites above (`pilot`, `scope-registry`, and `pilot-policy`, in
that order, each exactly once). It resolves and probes the tools
once, builds `aw-swe` once from this checkout, and runs every
case group over that single built artifact with its own scratch
namespace; it does not invoke the standalone suites as nested
`cargo xtask` commands. The aggregate needs Git, the pinned Ruff
first on `PATH`, and a real wrong-version Ruff supplied through
`AW_SWE_TEST_WRONG_RUFF` (the standalone `pilot` suite does not
need that variable, but the aggregate includes the pin cases
that do). It exits with code `0` only when every group ran and
every case matched its expected evidence, with code `1` when a
group ran but evidence mismatched, and with code `2` when a
case could not be built or run at all (including a missing or
invalid `AW_SWE_TEST_WRONG_RUFF`); infrastructure failure
outranks evidence mismatch, and a missing precondition is never
reported as a pass or a skip:

```powershell
cargo xtask release-check r1
```

`cargo xtask release-check protected-inputs` runs the standalone
protected-inputs suite. It builds `aw-swe` once from this checkout and
runs it in `--protected-inputs` mode over real fixture commits: each
base carries the checkout's real workflow, Ruff pins, and rule catalog
plus the tracked `fixtures/CFG-001/` policy, exception, and sample
files, and each head changes exactly one protected input (workflow,
pin, policy, rule severity, exception grant, or a head-only plugin),
in SHA-1 and SHA-256 repositories. Independent review records reach
the binary only through the harness-held stdin channel, never from a
file committed in a head, and the counter-proof Ruff from
`AW_SWE_TEST_WRONG_RUFF` serves as a second base pin. It needs Git,
the pinned Ruff first on `PATH`, and that real wrong-version Ruff
executable supplied by absolute path through
`AW_SWE_TEST_WRONG_RUFF`; it never downloads tools. It exits with
code `0` only when every case ran and matched its expected exit and
JSON evidence, with code `1` when evidence mismatched, and with code
`2` when a case could not be built or run at all, including an unset
or invalid `AW_SWE_TEST_WRONG_RUFF`. It is a standalone suite: it is
not part of the `r1` aggregate above or of the hosted gate job below.

```powershell
cargo xtask release-check protected-inputs
```

`cargo xtask release-check python-floor` runs the standalone Python
floor suite. It builds `aw-swe` once from this checkout and runs it
in `--protected-inputs` mode and through `doctor --coverage` over
real fixture commits whose base declares the `[python_floor]`
subsection: the tracked `fixtures/DEP-001/`, `fixtures/TST-006/`,
and `fixtures/SUP-003/` overlays (plus the tracked `SUP-001` cases)
prove the import-cycle, stage-mapping and text-collection,
stale-suppression, format, and typed legs, the base pin and base
declaration against head drift, and deliberately broken
Pyright/Python/Ruff environments over pairs that otherwise pass.
It needs Git, the pinned Ruff first on `PATH`, a wrong-version
Ruff through `AW_SWE_TEST_WRONG_RUFF`, the pinned Pyright on
`PATH`, and the pinned pytest interpreter named absolutely
through `AW_SWE_PYTHON`; it never downloads tools. It exits with
code `0` only when every case ran and matched its expected exit
and JSON evidence, with code `1` when evidence mismatched, and
with code `2` when a case could not be built or run at all,
including an unprovisioned pinned Pyright or Python interpreter.
It is a standalone suite: it is not part of the `r1` aggregate
above or of the hosted gate job below.

```powershell
cargo xtask release-check python-floor
```

`cargo xtask release-check rust-floor` runs the standalone Rust
floor suite. It builds `aw-swe` once from this checkout and runs
it in `--protected-inputs` mode and through `doctor --coverage`
over real fixture commits whose base declares both floors, each
language on its own workflow path: the tracked
`fixtures/rust-floor/` package proves the import-cycle,
zero-collection and stage-mapping, broad-suppression, format,
Clippy, metadata, and toolchain-pin legs, a head-side declaration
gaining no Rust legs, and the two-language doctor matrix with
per-language gap controls. It needs everything the Python floor
suite needs (Git, the pinned Ruff first on `PATH`, a wrong-version
Ruff through `AW_SWE_TEST_WRONG_RUFF`, the pinned Pyright on
`PATH`, and the pinned pytest interpreter named absolutely
through `AW_SWE_PYTHON`) plus the Rust toolchain pinned by this
checkout's `rust-toolchain.toml` installed with its rustfmt and
Clippy components; it never downloads tools. It exits with
code `0` only when every case ran and matched its expected exit
and JSON evidence, with code `1` when evidence mismatched, and
with code `2` when a case could not be built or run at all,
including an unresolvable pinned toolchain. It is a standalone
suite: it is not part of the `r2` aggregate above or of the
hosted gate job below.

```powershell
cargo xtask release-check rust-floor
```

`cargo xtask release-check java-floor` runs the standalone Java
floor suite. It builds `aw-swe` once from this checkout and
runs it in `--protected-inputs` mode and through
`doctor --coverage` over real fixture commits whose base
declares `[java_floor]`: the tracked `fixtures/java-floor/`
single-module project (the api/core/util slice chain over the
`integration` profile) proves acyclic and cycle-closing graph
edges, a legacy cycle, measured zero and failing Surefire
collection, a compile-blocked (unobservable) collection,
broad and near-miss suppression, stage-mapping drift,
incomplete graph extraction, pin drift, missing-JDK and
missing-Maven children, a head-side pin edit, and a head-only
declaration gaining no legs, independent native probe heads
for formatter drift, a plain `javac` error, and an
Error Prone-only diagnostic over a javac-accepted source
(each judged at its true `0`/`1`/`2` exit beside a clean
control and a wrong-formatter-pin gap), plus doctor clean,
failing-covered, zero-gap, and undeclared pairs. One joint
fixture base declares the Python, Rust, and Java floors
under a single policy: a single `doctor --coverage` report
over one clean head touching all three languages must exit
`0` with every language/axis row covered, and a head whose
Java stage collects zero tests — while its Java still
compiles and formats clean — must exit `2` with only the
Java stage row gapped and the Python and Rust rows covered.
It needs
Git, the pinned Ruff first on `PATH` with a wrong-version
Ruff through `AW_SWE_TEST_WRONG_RUFF` (the shared harness
counter-proof), and the Java toolchain pinned by
`tools/java-floor.lock` — the exact JDK and Maven
(`JAVA_HOME` / `MAVEN_HOME` or `PATH`) with the pinned
formatter, Error Prone, and Surefire artifacts already in the
default local Maven repository; it never downloads tools. It
exits `0` only when every case ran and matched, `1` on
evidence mismatch, and `2` when a case could not be built or
run at all, including an unresolvable pinned toolchain at
preflight. It is a standalone suite: it is not part of the
`r4` aggregate or of the hosted gate job below, and it runs
as the fourteenth group of the `r5` aggregate below.

```powershell
cargo xtask release-check java-floor
```

`cargo xtask release-check cpp-floor` runs the standalone C++
floor suite. It builds `aw-swe` once from this checkout and
runs it in `--protected-inputs` mode and through
`doctor --coverage` over real fixture commits whose base
declares `[cpp_floor]`: the tracked `fixtures/cpp-floor/`
two-unit CMake project (core and util over a shared header
directory) proves acyclic and cycle-closing include edges,
an unchanged legacy cycle, measured zero and unconfigurable
CTest collection, a drifted stage mapping, broad and
near-miss suppression, format drift, a compiler diagnostic,
a tidy-only diagnostic, a partial compilation database, a
drifted pin, a missing-tool child, a head-side pin edit, a
legacy broad suppression outside the changed lines, and a
head-only declaration gaining no legs, plus doctor clean,
zero-gap, partial-database-gap, and undeclared pairs. One
joint fixture base declares the Python, Rust, Java, and
C++ floors under a single policy: a single
`doctor --coverage` report over one clean head touching all
four languages must exit `0` with every language/axis row
covered, and a head whose C++ header adds an include the
pinned compile context cannot resolve must exit `2` with
only the C++ graph row gapped while the other languages
stay covered. It needs Git, the pinned Ruff first on `PATH` with
a wrong-version Ruff through `AW_SWE_TEST_WRONG_RUFF` (the
shared harness counter-proof), and the C++ toolchain pinned
by `tools/cpp-floor.lock` — the exact Clang, CMake, and
Ninja executables, provisioned in advance through
`LLVM_HOME`, `CMAKE_HOME`, and `NINJA_HOME` (or on
`PATH`); the joint doctor case additionally exercises the
Python, Rust, and Java legs in the same report, so those
toolchains must be provisioned as the `rust-floor` and
`java-floor` suites require. It never downloads tools. It
exits `0` only when every case ran and matched, `1` on
evidence mismatch, and `2` when a case could not be built
or run at all, including an unresolvable pinned toolchain
at preflight. It also runs as the fifteenth group of the
`r6` aggregate below, over that aggregate's one shared
preflight, build, and scratch root; the standalone suite
keeps its own scope and needs no other floor's toolchain.

```powershell
cargo xtask release-check cpp-floor
```

`cargo xtask release-check seam` runs the standalone seam suite.
It builds `aw-swe` once from this checkout and judges real Git
fixture repositories whose approved scope manifest declares a
use case: derivation from a reference diff (a broken range
writes no draft, a repeat derive never overwrites, and the draft
stays an uncommitted worktree file), the seam leg over
independent candidate heads (inside and outside the seam, deny
inside allow, excluded paths, both ends of renames and copies,
a self-widening candidate seam, a declared `uc` with no seam,
and no `uc` at all), widening granted only by a reasoned
extension in the approved manifest covering those paths, and
two-language
`doctor --coverage` over the shared floor base with each
language on its own workflow path (a clean pair covers all six
rows; one broken axis gaps only its own language and exits
`2`). It needs everything the Rust floor suite needs (Git, the
pinned Ruff first on `PATH`, a wrong-version Ruff through
`AW_SWE_TEST_WRONG_RUFF`, the pinned Pyright on `PATH`, the
pinned pytest interpreter named absolutely through
`AW_SWE_PYTHON`, and the checkout-pinned Rust toolchain with its
rustfmt and Clippy components), and it exits with code `0` only
when every case ran and matched, `1` on evidence mismatch, and
`2` when a case could not be built or run at all. It is a
standalone suite: it is not part of the `r2` aggregate above or
of the hosted gate job below.

```powershell
cargo xtask release-check seam
```

`cargo xtask release-check plugin-v1` runs the standalone
plugin-v1 acceptance suite. It builds `aw-swe` once from this
checkout and judges real Git fixture repositories whose base
declares the tracked sample plugin under `.swe/plugins/`: the
project convention over unique, duplicate, registry-only, and
docs-only heads at the severity bound in the base rule record;
protected base/head authority (a head that rewrites, deletes, or
adds plugin inputs still runs the base bytes and reports the
drift as `CFG-001`, a valid review downgrades only the drift,
and a head-only plugin never runs); required plugin failures
(invalid output, timeout, undeclared rule, missing runs, wrong
protocol, invalid coverage, and colliding declarations each
exit the child check `2` with their reason, beside a kept
blocker and a valid sibling); and `aw-swe plugin test` over the
sample, nondeterministic and fixture-writing scratch plugins,
and the frozen `template-v1` plugin replayed under the
protected host. It needs Git, the pinned Ruff first on `PATH`,
a wrong-version Ruff through `AW_SWE_TEST_WRONG_RUFF`, and a
provisioned Python interpreter — `AW_SWE_PYTHON` naming an
absolute interpreter path, or `python` on `PATH` — whose
directory offers the bare `python` name plugin manifests
declare. It exits with code `0` only when every case ran and
matched, `1` on evidence mismatch, and `2` when a case could
not be built or run at all, including a missing or invalid
interpreter preflight. It is a standalone suite: it is not part
of the `r2` or `r3` aggregates above or of the hosted gate job
below.

```powershell
cargo xtask release-check plugin-v1
```

`cargo xtask release-check skills-install` runs the standalone
skills-install acceptance suite. It builds `aw-swe` once, copies
the artifact into its own scratch namespace, and runs the real
`aw-swe skills install` and `aw-swe skills status` in a fresh
fixture home per case — the child's `HOME` and `USERPROFILE`
both point at that home, so your own home and environment are
never touched — from an empty working directory outside the
checkout: the embedded default install, verified file by file
against the checkout `skills/` inventory, the workspace version,
and independently recomputed SHA-256 digests, with a user file
left untouched and unmanaged; then an explicit `--source`
override bundle whose marker must carry the source version, not
the binary's; then edited-file and missing-file cases that
status must report by path with its own exit `1`; and finally
missing and invalid explicit sources, which must fail with a
diagnostic and leave neither a marker nor a fallback default
install. It needs only the Rust toolchain to build `aw-swe`.
It exits with code `0` only when every case ran and matched,
`1` on evidence mismatch, and `2` when a case could not be
built or run at all. It is a standalone suite: it is not part
of the `r2` or `r3` aggregates above or of the hosted gate job
below.

```powershell
cargo xtask release-check skills-install
```

`cargo xtask release-check workflow` runs the standalone
workflow gate: a non-OMP consumer harness that drives the built
`aw-swe` binary with plain JSON context and receipt files and
Git only, over the WF-01–WF-08 scenario matrix shared with
`plugins/agent-workflow/README.md`. Since the repo cutover the
harness is receipt-primary: the receipt is the canonical freeze
and verification carrier, stale-PASS replay and staging drift
(by index or worktree surface, including post-review mutation)
are blocked by the canonical receipt phases, and the candidate
manifest comparison survives only as explicitly labelled
rollback-path coverage proving the fallback carrier still blocks
drift. It is not a member of the `r2` or `r3` aggregates above or
of the hosted gate job below.

```powershell
cargo xtask release-check workflow
```

`cargo xtask release-check workflow-bundle` runs the standalone
workflow-bundle gate. It builds `aw-swe` once and, in an isolated
trial home per case (`HOME` and `USERPROFILE` both pinned to the
trial root for the child only), installs the first-party workflow
bundle with `aw-swe skills install --source plugins/agent-workflow`
and compares the installed inventory, bundle version, and SHA-256
digests directly against the canonical skill files under
`plugins/agent-workflow/` and against the install marker it wrote.
Edited or deleted payload files must make `skills status` exit `1`; a
wrong explicit `--source` must be refused with exit `2` and no
fallback to the embedded default bundle; neighboring files seeded in
the trial home — a CAS-named skill, a roles-directory file, and a
config file — must stay byte-identical; and after a different pack is
installed into the same home, the canonical comparison must still
reject its marker even though `skills status` is green for that pack.
The bundle is one-way (`repository → bundle → install`) and is not
part of the embedded default bundle; see
`plugins/agent-workflow/README.md`. It is not a member of the `r2` or
`r3` aggregates above or of the hosted gate job below.

```powershell
cargo xtask release-check workflow-bundle
```

`cargo xtask release-check skills-content` runs the standalone
skills-content acceptance suite. It builds `aw-swe` once, copies
the artifact into its own scratch namespace, and runs the real
`aw-swe skills install` with no `--source` in a fresh fixture
home — the child's `HOME` and `USERPROFILE` both point at that
home, so your own home and environment are never touched — from
an empty working directory outside the checkout. It then judges
the installed payload: exactly the six managed skill files are
present and recorded in the install marker, every installed
file matches the checkout bytes with independently recomputed
SHA-256 digests, and each installed file carries the required
shape (front matter naming its slug with a concrete
`Use when …` description trigger, a body within budget, a
non-binding statement, a `For verifier usage, run aw-swe --help`
pointer with no stale `aw-swe explain` reference, and an
instruction to set `base` before verifying).
The final verify line is part of that shape: the last non-empty
line of the final code block must be exactly
`aw-swe check --changed "$base"`, preceded by a preamble telling
the reader to set the shell variable `base` to the intended
commit or ref and run from the target repository. The bare form
`aw-swe check --changed` is a mismatch under this contract and
fails naming the file, because the CLI requires a base value.
The suite never runs `aw-swe explain` (no such command exists);
it judges the help pointer, the absence of stale explain
references, and the final line as installed text.
Finally it checks a clean `skills status` reporting every
installed file matched, hand-edits one installed file, and
requires status to report drift for exactly that path. It
needs only the Rust toolchain to build `aw-swe`. It exits
with code `0` only when every case ran and matched, `1` on
evidence mismatch, and `2` when a case could not be built or
run at all. It is a standalone suite: it is not part of the
`r2` or `r3` aggregates above or of the hosted gate job below,
but its prepared entry can be called once by an aggregate
coordinator over shared setup.

```powershell
cargo xtask release-check skills-content
```

`cargo xtask release-check change-hygiene` runs the standalone
change-hygiene suite. It builds `aw-swe` once from this checkout
and runs it in `--protected-inputs` mode (and through
`doctor --coverage` where a case combines the Python floor) over
real fixture commits whose base declares the `[change_hygiene]`
subsection from the tracked shared fixture policy: the
per-commit added-line budget at both edges of each band, a
blocking commit later reverted, a merge measured against its
first parent, the declared POSIX and Windows absolute-path forms
with their exact deployment allows, both pinned Gitleaks
detectors over inert canaries spliced into the tracked red
placeholder in scratch only (findings always redacted, candidate
allow comments and ignore files ignored, unchanged-line matches
filtered), denied tracked destinations with the exact shipped
allow, head tampering with the policy, rule severity, or scanner
pin (the base still judges; an approved review only downgrades
the drift), a scanner made unreachable in-process, no-opt-in
bases that need no scanner, the combined Python floor with its
unsupported-collection gap, and the critical trust and rename
pairs under Git SHA-256. It needs Git, the pinned Ruff first on
`PATH`, a wrong-version Ruff through `AW_SWE_TEST_WRONG_RUFF`,
the pinned Pyright on `PATH`, the pinned pytest interpreter
named absolutely through `AW_SWE_PYTHON`, and the pinned
Gitleaks on `PATH`; it never downloads tools, runs nested Cargo,
or executes candidate code. It exits with code `0` only when
every case ran and matched its expected exit and JSON evidence,
with code `1` when evidence mismatched, and with code `2` when
a case could not be built or run at all, including an
unprovisioned pinned tool at preflight. It is a standalone
suite: it is not part of the `r1` aggregate above or of the
hosted gate job below.

```powershell
cargo xtask release-check change-hygiene
```

`cargo xtask release-check edge-policy` runs the standalone
declared-edge suite. It builds `aw-swe` once from this checkout
and runs it in `--protected-inputs` mode and through
`doctor --coverage` over real fixture commits: the Python graph
over the tracked `fixtures/DEP-002/` modules with the tracked
edge-policy fragment merged onto the Python floor fixture
policy, and the Cargo graph over a scratch copy of this
workspace's own tracked root and member manifests under the
real dogfood declaration. The cases prove a denied Python
import and its allowed neighbor, a head policy that widens the
denied edge (base topology still governs, approved review only
downgrades the drift), an unparseable module as an incomplete
required run, and the workspace's own denied and allowed
dependency neighbors plus an unchanged graph. It needs Git,
the pinned Ruff first on `PATH`, a wrong-version Ruff through
`AW_SWE_TEST_WRONG_RUFF`, the pinned Pyright on `PATH`, and the
pinned pytest interpreter named absolutely through
`AW_SWE_PYTHON`; it never downloads tools or runs Cargo on a
candidate. It exits with code `0` only when every case ran and
matched its expected exit and JSON evidence, with code `1`
when evidence mismatched, and with code `2` when a case could
not be built or run at all, including an unprovisioned pinned
Pyright or Python interpreter at preflight. It is a standalone
suite: it is not part of the `r1` aggregate above or of the
hosted gate job below.

```powershell
cargo xtask release-check edge-policy
```

`cargo xtask release-check schema-description` runs the standalone
schema-description suite. It builds `aw-swe` once from this checkout
and runs it in `--protected-inputs` mode (JSON and text) and through
`doctor --coverage` over real base/head commits whose base declares
the Python floor and opts a JSON Schema artifact in through
`[schema_description]`: the tracked `fixtures/DOC-005/` red/green
artifacts prove the registered red and green pair, an unregistered
sibling copy, a base without the opt-in, a deleted or malformed
registered artifact, head opt-out and approved-review replay against
the base binding, and doctor coverage with its unsupported-collection
gap counter-proof. It needs Git, the pinned Ruff first on `PATH`, a
wrong-version Ruff through `AW_SWE_TEST_WRONG_RUFF`, the pinned
Pyright on `PATH`, and the pinned pytest interpreter named absolutely
through `AW_SWE_PYTHON`; it never downloads tools, runs nested Cargo,
or executes candidate code. It exits with code `0` only when every
case ran and matched its expected exit and JSON evidence, with code
`1` when evidence mismatched, and with code `2` when a case could not
be built or run at all, including an unprovisioned pinned tool at
preflight. It is a standalone suite: it is not part of the `r1`
aggregate above or of the hosted gate job below.

```powershell
cargo xtask release-check schema-description
```

`cargo xtask release-check r2` runs the aggregate of the eight
case groups above (`pilot`, `scope-registry`, and `pilot-policy`,
then `protected-inputs`, `python-floor`, `edge-policy`,
`change-hygiene`, and `schema-description`, in that order, each
exactly once). It resolves and probes every tool once at
preflight, builds `aw-swe` once from this checkout, and runs
every group over that single built artifact with its own scratch
namespace under one aggregate scratch root; it calls each
group's prepared entry directly and does not invoke the
standalone suites as nested `cargo xtask` commands. The
aggregate needs Git, the pinned Ruff first on `PATH`, a real
wrong-version Ruff supplied absolutely through
`AW_SWE_TEST_WRONG_RUFF`, the pinned Pyright on `PATH`, the
pinned pytest interpreter named absolutely through
`AW_SWE_PYTHON`, and the pinned Gitleaks on `PATH`; it never
downloads tools, runs nested Cargo, or executes candidate code.
It exits `0` only when all eight groups ran and matched, `1` on
evidence mismatch, and `2` on preflight, build, or unbuilt-case
failure (infrastructure outranks mismatch; a failing group does
not stop the rest). Standalone selectors and `r1` keep their
meanings, and a green `r2` is local evidence only, not a hosted
rollout:

```powershell
cargo xtask release-check r2
```

`cargo xtask release-check r3` runs the ten-group aggregate: the
eight `r2` groups above in the same order, then `rust-floor` and
`seam`, each exactly once over one shared preflight, one built
`aw-swe`, and one scratch root with a namespace per group. It
needs everything `r2` needs plus the Rust toolchain pinned by
this checkout's `rust-toolchain.toml` with its rustfmt and
Clippy components, validated at preflight. Exit codes,
attribution, and the local-evidence limit are as for `r2`,
applied to all ten groups; `r2` keeps its scope and needs no
Rust toolchain, and standalone selectors keep their meanings.

`cargo xtask release-check r4` runs the thirteen-group
aggregate: the ten `r3` groups in the same order, then
`plugin-v1`, `skills-install`, and `skills-content`, each
exactly once over one shared preflight, build, and scratch
root. It needs everything `r3` needs plus the plugin Python
interpreter (`AW_SWE_PYTHON` or `python` on `PATH` from a
directory offering a bare `python`), validated at preflight
before any group runs. Exit codes and attribution are as for
`r2`, applied to all thirteen groups; `r2` and `r3` keep their
scopes, and a green `r4` is local evidence only, not a hosted
rollout:

```powershell
cargo xtask release-check r3
cargo xtask release-check r4
cargo xtask release-check r5
cargo xtask release-check r6
```

`cargo xtask release-check r5` runs the fourteen-group
aggregate: the thirteen `r4` groups in the same order, then
`java-floor`, each exactly once over one shared preflight,
build, and scratch root with a namespace per group. It needs
everything `r4` needs plus the Java toolchain pinned by
`tools/java-floor.lock` — the exact JDK and Maven
(`JAVA_HOME` / `MAVEN_HOME` or `PATH`) with the pinned
formatter, Error Prone, and Surefire artifacts already in
the default local Maven repository — validated at preflight
before any group runs; it never downloads tools. Exit codes
and attribution are as for `r2`, applied to all fourteen
groups; `r2`, `r3`, and `r4` keep their scopes and need no
Java toolchain, and a green `r5` is local evidence only, not
a hosted rollout.

`cargo xtask release-check r6` runs the fifteen-group
aggregate: the fourteen `r5` groups in the same order, then
`cpp-floor`, each exactly once over one shared preflight,
build, and scratch root with a namespace per group. It needs
everything `r5` needs plus the C++ toolchain pinned by
`tools/cpp-floor.lock` — the exact Clang, CMake, and Ninja
executables, provisioned in advance through `LLVM_HOME`,
`CMAKE_HOME`, and `NINJA_HOME` (or on `PATH`) — validated at
preflight before any group runs; it never downloads tools.
Exit codes and attribution are as for `r2`, applied to all
fifteen groups; `r2` through `r5` keep their scopes and need
no C++ toolchain, and a green `r6` is local evidence only,
not a hosted rollout.

Any other input — an unknown subcommand or suite (for example
`cargo xtask release-check bogus`), or extra arguments — writes a
diagnostic naming the unsupported input plus usage to stderr, writes
nothing to stdout, and exits with code 2. It does not report success.

## CI gate (GitHub Actions)

Every pull request targeting `main` runs the single `aw-swe-gate` job
defined in `.github/workflows/aw-swe.yml` on `ubuntu-24.04`, and the
same job also runs on pushes to `main`. There are no path filters,
so a documentation-only change runs the gate too. After setup, the
job runs these commands in order:

```bash
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo xtask release-check r1
```

The job is green only when every step succeeds; no gate step is
skipped or allowed to fail silently, so the aggregate step decides
the job together with the formatting and Clippy baselines.

Setup reads the Rust channel and components from
`rust-toolchain.toml` and installs Python 3.12. It then reads both
Ruff pins — the production pin in `tools/ruff.lock` and the
test-only counter-proof pin in `tools/ruff-fixture.lock`
(currently `0.11.12`) — downloads each wheel separately, installs
each version into its own virtual environment under `.tmp/`, and
probes both executables with `--version`. Only the production
environment goes first on `PATH`; the counter-proof executable is
passed to the gate by absolute path in `AW_SWE_TEST_WRONG_RUFF`, as
the `release-check r1` prerequisites above require. The workflow
needs no secrets and runs with `contents: read` permission only.

To re-run the gate locally, install the pinned toolchain and the
production Ruff as described under Prerequisites, install the
counter-proof Ruff version named in `tools/ruff-fixture.lock` into
a separate environment, put only the production environment first
on `PATH`, set `AW_SWE_TEST_WRONG_RUFF` to the counter-proof `ruff`
executable file, and run the three commands above from the
repository root.

Downloaded Cargo registry files and Ruff wheels may be cached,
but cache restore and save run only on pushes to `main`; pull
request runs neither restore nor save. A cache hit never replaces
installation or probing: setup always installs and probes the
pinned versions.

Enforcement: since R1.S5, `aw-swe-gate` is a required status check on
`main` — a pull request cannot merge while the check is failing or
pending. The requirement covers only this job's green/red verdict.
The gate still runs the workflow, pins, policy, and rules exactly as
they appear in the checked pull request head, so this job by itself
does not protect those inputs from being changed by the change under
review. The opt-in `check --protected-inputs` mode above is not
wired into this job; hosted enforcement would additionally need a
trusted caller supplying both commit OIDs and any review record from
outside the candidate.

## Layout

- `crates/swe-cli/` — `aw-swe` binary package (`aw-swe check`).
- `crates/` — the other workspace crates behind the check: the Git changed-set, the built-in suppression predicate, the pinned-Ruff adapter, and the report model and formatters.
- `xtask/` — internal tooling binary (`cargo xtask release-check pilot`, `cargo xtask release-check pilot-policy`, `cargo xtask release-check plugin-v1`, `cargo xtask release-check java-floor`, `cargo xtask release-check cpp-floor`, `cargo xtask release-check protected-inputs`, `cargo xtask release-check python-floor`, `cargo xtask release-check rust-floor`, `cargo xtask release-check schema-description`, `cargo xtask release-check seam`, `cargo xtask release-check skills-content`, `cargo xtask release-check skills-install`, `cargo xtask release-check r1`, `cargo xtask release-check r2`, `cargo xtask release-check r3`, `cargo xtask release-check r4`, `cargo xtask release-check r5`, and `cargo xtask release-check scope-registry`).
- `rules/*.toml` — the embedded rule catalog: `SUP-001` (suppression), `SCP-001` (scope), `SCP-004` (seam narrowing for a declared use case), `SUP-002` (grant data validated by `doctor`), `CFG-002` (the required Ruff run is attributed to the pinned version in `tools/ruff.lock`), `DEP-004` (the advisory file-budget ratchet), `DEP-001` (new import cycles in the declared Python graph), `TST-006` (declared stage mapped to its workflow job with positive collection), and `SUP-003` (stale inline `# noqa: F401` under the base Ruff pin), and `DOC-005` (non-empty descriptions on the required fields of schema exports registered in the base policy).
- `tools/ruff.lock` — the single pinned Ruff version read by the adapter as `RUFF_VERSION`.
- `tools/ruff-fixture.lock` — the test-only counter-proof Ruff version installed by CI for the release-check pin cases; never embedded in the product.
- `.github/workflows/aw-swe.yml` — the `aw-swe-gate` job that runs formatting, Clippy, and the aggregate release check on pull requests targeting `main` and on pushes to `main`.
- `fixtures/SUP-001/` — tracked pilot cases that the release-check suite turns into real commits.
- `docs/` — documentation.
- `skills/` — the six default skill files embedded in the binary for `aw-swe skills install`.
- `plugins/acme-tools/` — the sample protocol-1 plugin (with the frozen `template-v1/` replay plugin), exercised by `aw-swe plugin test` and committed into fixture repositories under `.swe/plugins/acme-tools/` for protected checks.
