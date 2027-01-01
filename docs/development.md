# Development

This page holds the build-from-source and maintainer material
that used to live in the top-level README: prerequisites, build
and check commands, internal `cargo xtask` tooling, the CI gate,
and the repository layout in detail.

For worked examples and trust guidance per lane, see the
[guide](guide.md). For exact command flags and exit codes, see
the generated [CLI reference](cli.md); for the rule catalog, see
the generated [rules reference](rules.md).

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
(see the guide's check section): the report adds a `CFG-002` finding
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

`cargo xtask release-package [--output <dir>] [--allow-dirty]` builds
the locked Windows x64 binary and writes the versioned zip, its
`.sha256` sidecar, and `install.ps1` (default `target/release-package`).
It refuses a dirty tracked tree unless `--allow-dirty` is passed.

The separate opt-in reference path is:

```powershell
cargo xtask release-package --reference --output <dir>
```

It writes `aw-swe-reference-2.0.0-alpha.1-windows-x64.zip` and its
`.sha256` sidecar to the output directory (default
`target/release-package`). The ZIP carries the baseline guide, catalog,
fixtures, replay scripts, pins, inventory, provenance manifest, and
Windows x64 binary. It does not include `install.ps1`, change the stable
package, or publish anything. Reference packaging requires a clean
tracked tree and does not accept `--allow-dirty`.

The separate planner opt-in path is:

```powershell
cargo xtask release-package --planner-reference --output <dir>
```

It writes `aw-swe-reference-2.0.0-alpha.5-windows-x64.zip` and its
`.sha256` sidecar to the output directory (default
`target/release-package`). The ZIP carries the source-built `aw-swe.exe`,
generated catalog lock, `schema/plan-v1.schema.json`, planner guide and
report reference, and the canonical `fixtures/planner/` replay inputs and
launcher. It does not include `install.ps1`, change the stable or earlier
reference packages, or publish anything. Reference packaging requires a
clean tracked tree and does not accept `--allow-dirty`.

The separate verification opt-in path is:

```powershell
cargo xtask release-package --verification-reference --output <dir>
```

It writes `aw-swe-reference-2.0.0-alpha.6-windows-x64.zip` and its
`.sha256` sidecar to the output directory (default
`target/release-package`). The ZIP carries the source-built `aw-swe.exe`,
generated catalog lock, `schema/plan-v1.schema.json` and
`schema/plan-verification-v1.schema.json`, the plan report reference,
guide and CLI docs, and the canonical `fixtures/planner/` replay inputs and
launcher including the opt-in verification-state harness. It does not
include `install.ps1`, daily `.swe/` configuration, caches or state
databases, `artifacts/`, ignored or untracked files, or `target/`
leftovers, and it does not change the stable or earlier reference packages
or publish anything. Reference packaging requires a clean tracked tree and
does not accept `--allow-dirty`.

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

The workflow bundle and its consumer harness now live in CAS
([triet4p/coding-agent-stacks#1](https://github.com/triet4p/coding-agent-stacks/pull/1),
merged as `dfe9d22`): the `workflow` and `workflow-bundle`
release-check gates are retired from this repository, along with
the drawio cases in the `plugin-v1` gate. See decision
[86](https://github.com/triet4p/awesome-swe/blob/main/docs/research/86-cli-connector-skills-decision.md):
aw-swe owns the CLI and how to call it; CAS owns workflow orchestration
and the drawio plugin.

`cargo xtask release-check skills-content` runs the standalone
skills-content acceptance suite. It builds `aw-swe` once, copies
the artifact into its own scratch namespace, and runs the real
`aw-swe skills install` with no `--source` in a fresh fixture
home — the child's `HOME` and `USERPROFILE` both point at that
home, so your own home and environment are never touched — from
an empty working directory outside the checkout. It then judges
the installed payload: exactly the checkout `skills/` tree (the
eight folder skills and their references) is present and
recorded in the install marker, every installed file matches
the checkout bytes with independently recomputed SHA-256
digests, and each installed `SKILL.md` carries the required
shape (front matter whose `name` equals its folder, a concrete
`Use when …` description trigger, a body within its line cap —
30 lines for the router, 60 for domain skills — and every
internal `references/…` pointer resolving to an installed file).
Finally it checks a clean `skills status` reporting every
installed file matched, hand-edits one installed file, and
requires status to report drift for exactly that path. Every
domain skill (every folder except the router and the schema
skill) must also carry at least one
`../aw-swe-schema/references/` pointer. It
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

`cargo xtask release-check schema-docs` runs the standalone
schema-docs suite, the anti-drift gate between the serde
shapes, the shipped JSON schemas, the per-command help, and
the `aw-swe-schema` references. Leg A runs the in-crate
`schema_docs_*` tests (`cargo test --workspace schema_docs`
runs them directly): exhaustive struct literals and
destructuring (so an added, renamed, or removed field breaks
compilation), serialized key sets compared exactly with the
documented field tables in
`skills/aw-swe-schema/references/`, enum value sets, the
schema version constants, and the `schema/context.schema.json`
and `schema/result.schema.json` property sets. Leg B builds
`aw-swe` once, runs `aw-swe --help` and the seventeen
per-command `--help` paths (each must exit 0 and print its
own section), requires the top-level help to contain every
lane section heading, requires every pointer named in help
(schema references, the two JSON schemas, and
`plugins/acme-tools`) to resolve to an existing file, and
requires `docs/cli.md` to match fresh captures through the
same render `cargo xtask docs cli --check` uses. It needs
only the Rust toolchain, so it runs on the hosted
`ubuntu-24.04` gate. Exit codes are `0` only when every leg
ran and matched, `1` on drift, and `2` when a case could not
be built or run. It is a standalone suite and is not part of
the `r1`-`r6` aggregates; the hosted `aw-swe-gate` job runs
it (with `cargo xtask docs cli --check` and
`cargo xtask docs rules --check`) after Clippy and before
the `r1` release check.

```powershell
cargo xtask release-check schema-docs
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
review. The opt-in `check --protected-inputs` mode described in the [guide](guide.md) is not
wired into this job; hosted enforcement would additionally need a
trusted caller supplying both commit OIDs and any review record from
outside the candidate.

## Layout

- `crates/swe-cli/` — `aw-swe` binary package (`aw-swe check`).
- `crates/` — the other workspace crates behind the check: the Git changed-set, the built-in suppression predicate, the pinned-Ruff adapter, and the report model and formatters.
- `xtask/` — internal tooling binary (`cargo xtask release-check pilot`, `cargo xtask release-check pilot-policy`, `cargo xtask release-check plugin-v1`, `cargo xtask release-check java-floor`, `cargo xtask release-check cpp-floor`, `cargo xtask release-check protected-inputs`, `cargo xtask release-check python-floor`, `cargo xtask release-check rust-floor`, `cargo xtask release-check schema-description`, `cargo xtask release-check schema-docs`, `cargo xtask release-check seam`, `cargo xtask release-check skills-content`, `cargo xtask release-check skills-install`, `cargo xtask release-check r1`, `cargo xtask release-check r2`, `cargo xtask release-check r3`, `cargo xtask release-check r4`, `cargo xtask release-check r5`, and `cargo xtask release-check scope-registry`).
- `rules/*.toml` — the embedded rule catalog: `SUP-001` (suppression), `SCP-001` (scope), `SCP-004` (seam narrowing for a declared use case), `SUP-002` (grant data validated by `doctor`), `CFG-002` (the required Ruff run is attributed to the pinned version in `tools/ruff.lock`), `DEP-004` (the advisory file-budget ratchet), `DEP-001` (new import cycles in the declared Python graph), `TST-006` (declared stage mapped to its workflow job with positive collection), and `SUP-003` (stale inline `# noqa: F401` under the base Ruff pin), and `DOC-005` (non-empty descriptions on the required fields of schema exports registered in the base policy).
- `tools/ruff.lock` — the single pinned Ruff version read by the adapter as `RUFF_VERSION`.
- `tools/ruff-fixture.lock` — the test-only counter-proof Ruff version installed by CI for the release-check pin cases; never embedded in the product.
- `.github/workflows/aw-swe.yml` — the `aw-swe-gate` job that runs formatting, Clippy, and the aggregate release check on pull requests targeting `main` and on pushes to `main`.
- `fixtures/SUP-001/` — tracked pilot cases that the release-check suite turns into real commits.
- `docs/` — documentation.
- `skills/` — the eight default folder skills (twenty-eight files with references, including `aw-swe-schema`) embedded in the binary for `aw-swe skills install`.
- `plugins/acme-tools/` — the sample protocol-1 plugin (with the frozen `template-v1/` replay plugin), exercised by `aw-swe plugin test` and committed into fixture repositories under `.swe/plugins/acme-tools/` for protected checks.
