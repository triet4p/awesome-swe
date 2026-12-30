# awesome-swe

Policy-gated checks for Git changes. `aw-swe` verifies a change
against committed policy, scopes, receipts, and rule catalogs.

Release 1.0.4 targets Windows x64. Worked examples and trust
guidance per lane live in the [guide](docs/guide.md).

## Install

Recommended on Windows x64: the PowerShell installer from the
1.0.4 release. It verifies the zip checksum before touching
anything, sets your user `PATH`, and adds an `aw-swe`
function to your PowerShell profile.

```powershell
Invoke-WebRequest https://github.com/triet4p/awesome-swe/releases/download/v1.0.4/install.ps1 -OutFile install.ps1
.\install.ps1
aw-swe --help
```

Portable alternative: download `aw-swe-cli-1.0.4.zip` and
`aw-swe-cli-1.0.4.zip.sha256` from the same release, verify the
checksum, extract, and put the folder on `PATH` (or call
`.\aw-swe.exe` directly).

Building from source is the developer path; see
[development](docs/development.md) for prerequisites and build
commands.

## Quickstart

```powershell
aw-swe check --changed <base> --json
aw-swe skills install
aw-swe skills status
```

Exit `1` is a completed check that blocks; exit `2` means the
result is incomplete. Exact codes per lane are in the
[CLI reference](docs/cli.md).

## Command index

Exact flags and exit codes are generated from `aw-swe --help`
in the [CLI reference](docs/cli.md); this table only routes by
intent.

| Intent | Lane |
|---|---|
| Verify a change against committed policy | `check` |
| Create or judge against an approved scope manifest | `scope init` / `scope check` |
| Derive a seam draft (a draft, never an approval) | `scope seam derive` |
| Lint a catalog snapshot and replay its fixtures | `doctor` |
| Report metrics only; never gates | `audit` |
| Preview a repository read-only; no gates, writes, or approvals | `preview` |
| Form a headless shadow plan at a boundary, with opt-in caller-granted execution | `plan` |
| Reconcile bounded observer events against a fresh Git snapshot | `observer batch` |
| Passively batch OMP tool results; attach caller work/attempt only when exact runtime identities are observed | [Opt-in OMP extension and alpha.3 package guide](integrations/omp/README.md) |
| Capture commit-time Git metadata and reconcile at an explicit caller-owned boundary | [Opt-in Git post-commit signal](integrations/git/README.md) |
| Freeze a receipt or verify one later | `receipt capture` / `receipt verify` |
| Test a plugin locally as trusted code (not a sandbox) | `plugin test` |
| Install a skills bundle; report drift against its marker | `skills install` / `skills status` |

## Local baseline replay

Maintainers can replay the checked-in v1 fixtures with an explicit
`aw-swe` executable. The runner does not download or build the binary;
it creates disposable Git repositories under `-Scratch` and writes the
command ledger under `-Output`.

```powershell
$Aw = (Get-Command aw-swe -ErrorAction Stop).Source
$Scratch = [IO.Path]::GetFullPath((Join-Path (Split-Path $PWD.Path -Parent) 'aw-swe-replay-scratch'))
$Output = [IO.Path]::GetFullPath('.\.tmp\aw-swe-replay-output')
powershell -NoProfile -File .\tools\replay-baseline.ps1 `
  -Binary $Aw -Scratch $Scratch -Output $Output
```

`-Binary`, `-Scratch`, and `-Output` must be absolute paths; scratch must
be outside the checkout. The ledger records each command, exit, fixture
refs, and policy source. Plugin and gate cases use trusted local fixtures
with process-scoped environment allowlists. This is not an OS network
sandbox; do not use it to execute untrusted plugins or gates.

## Opt-in OMP observer (alpha.3)

The separate Windows x64 pilot route is `cargo xtask release-package --omp-reference`.
It builds the source-built `2.0.0-alpha.3` package without publishing it or
changing stable installation. Verify its archive digest and manifest before
loading the explicitly selected OMP extension; see the
[package and trust guide](integrations/omp/README.md).

## Doc map

- [Guide](docs/guide.md) — worked examples and trust guidance per lane.
- [Opt-in baseline reference package](BASELINE.md) — verify, extract, replay, and remove an owner-authorized package.
- [Development](docs/development.md) — prerequisites, build, internal tooling, CI gate, layout detail.
- [CLI reference](docs/cli.md) — generated command index, flags, and exit codes.
- [Opt-in OMP observer](integrations/omp/README.md) — explicit load, trusted binary/root configuration, passive event semantics, and capability gaps.
- [Opt-in Git post-commit signal](integrations/git/README.md) — caller-owned hook setup, immutable commit-time OIDs, and read-only reconciliation boundaries.
- [Rules reference](docs/rules.md) — generated rule catalog.
- [Preview report schema reference](skills/aw-swe-schema/references/preview-report.md) — versioned `preview --json` fields and unknown-field policy.
- [Plan report schema reference](skills/aw-swe-schema/references/plan-report.md) — versioned `plan --json` pre-run plan, optional execution shadow, and caller runner spec.
- [CHANGELOG](CHANGELOG.md) — release history and upgrade notes.
- [Sprint plan](https://github.com/triet4p/awesome-swe/blob/main/docs/plan/R9.S1.md) — current packaging plan (not in the release zip).

## Layout

- `crates/` — workspace crates behind the `aw-swe` binary.
- `xtask/` — internal tooling (`cargo xtask ...`).
- `rules/*.toml` — embedded rule catalog; policy source of truth.
- `docs/` — guide, development, and generated references.
- `skills/` — default skills bundle embedded in the binary.
- `plugins/acme-tools/` — sample protocol-1 plugin for `plugin test`.

See [development](docs/development.md) for the full layout.

## CI gate

The `aw-swe-gate` GitHub Actions job is a required status check
on `main`. It runs formatting, Clippy, and the `r1` release
check on pull requests and pushes; see
[development](docs/development.md) for details and caveats.
