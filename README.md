# awesome-swe

Policy-gated checks for Git changes. `aw-swe` verifies a change
against committed policy, scopes, receipts, and rule catalogs.

Release 1.0.2 targets Windows x64. Worked examples and trust
guidance per lane live in the [guide](docs/guide.md).

## Install

Recommended on Windows x64: the PowerShell installer from the
1.0.2 release. It verifies the zip checksum before touching
anything, sets your user `PATH`, and adds an `aw-swe`
function to your PowerShell profile.

```powershell
Invoke-WebRequest https://github.com/triet4p/awesome-swe/releases/download/v1.0.2/install.ps1 -OutFile install.ps1
.\install.ps1
aw-swe --help
```

Portable alternative: download `aw-swe-cli-1.0.2.zip` and
`aw-swe-cli-1.0.2.zip.sha256` from the same release, verify the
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
| Freeze a receipt or verify one later | `receipt capture` / `receipt verify` |
| Test a plugin locally as trusted code (not a sandbox) | `plugin test` |
| Install a skills bundle; report drift against its marker | `skills install` / `skills status` |

## Doc map

- [Guide](docs/guide.md) — worked examples and trust guidance per lane.
- [Development](docs/development.md) — prerequisites, build, internal tooling, CI gate, layout detail.
- [CLI reference](docs/cli.md) — generated command index, flags, and exit codes.
- [Rules reference](docs/rules.md) — generated rule catalog.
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
