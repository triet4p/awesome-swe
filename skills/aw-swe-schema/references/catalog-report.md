# Catalog init report

Source of truth: `crates/swe-app/src/catalog_init.rs`
(`CatalogInitReport`, `CatalogFileEntry`); the text rendering is
`report_text` in `crates/swe-cli/src/catalog.rs`.

`aw-swe catalog init` vendors the rule records embedded in the
running binary into `<root>/rules/<id>.toml`. The embedded
catalog is the only source: the worktree `rules/` tree is never
read, no file is deleted, nothing outside `<root>/rules/` is
written, and no commit is created. This reference pins the
report the command prints, in text and with `--json`.

This is serialize-only output: consumers read it, they do not
feed it back. Every field below is always present; no field is
omitted when empty.

## CatalogInitReport

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `root` | string | Yes | OS path string (backslashes on Windows) | Repository root the records were vendored into |
| `version` | string | Yes | Bare package version of the binary, e.g. `1.0.1` (no leading `v`) | Version of the binary whose embedded catalog was vendored |
| `written` | CatalogFileEntry[] | Yes | Embedded-catalog order (sorted by file name) | Records created, or overwritten under `--force` |
| `unchanged` | CatalogFileEntry[] | Yes | Embedded-catalog order (sorted by file name) | Records already identical to the embedded contents; the existing file is left as it is |
| `conflicts` | CatalogFileEntry[] | Yes | Embedded-catalog order (sorted by file name) | Records whose existing file differs from the embedded contents and was left untouched; non-empty means exit `1` |

### CatalogFileEntry

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `id` | string | Yes | Record id, as in the record's `id` field | The vendored rule record |
| `path` | string | Yes | OS path string (backslashes on Windows) | Destination path inside the target root's `rules/` directory |

## Text and JSON forms

The default text form prints `root:` and `version:` lines, then
the `written: <n>`, `unchanged: <n>`, and `conflicts: <n>`
sections — always all three, even when a count is `0` — with one
`  <id> <path>` line per entry under its heading:

```
root: path/to/repo
version: 1.0.1
written: 1
  HYG-001 path/to/repo/rules/HYG-001.toml
unchanged: 0
conflicts: 0
```

With `--json` the command prints one JSON object with exactly
the keys `root`, `version`, `written`, `unchanged`, and
`conflicts`; each list entry is an object with exactly the keys
`id` and `path`. There are no other keys in either form.

## Selection and dispositions

With neither selector every embedded record is vendored.
`--only <id,id,...>` vendors only the named record ids;
`--trigger <t,t,...>` vendors only records carrying at least
one named trigger (repeatable; valid values come from the
embedded catalog — currently `cargo`, `exceptions`, `git`,
`python`). The two selectors cannot be combined. Spaces around
elements are trimmed; an empty element, an unknown id, or an
unknown trigger is a usage error (exit `2`, naming the valid
values) detected before anything is written.

Per selected record: a missing destination is created
(`written`); a destination identical to the embedded contents
is `unchanged`; a differing destination is kept untouched and
reported under `conflicts`, unless `--force` overwrites it
(then it is `written`). Other selected records are still
processed either way.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Vendored with no conflicts: every selected record was written or already unchanged |
| `1` | Conflicts reported and left untouched: a differing file without `--force`; the full report is still printed |
| `2` | Usage error or incomplete: unknown or empty selector values, both selectors combined, a missing or unwritable `--root`, or an unreadable or unwritable destination. Usage errors print `error: ...` plus the usage text to stderr and print no report |

## Limits of this command

Only the `rules/*.toml` records are vendored. The `doctor`
replay fixtures (`fixtures/<id>/...`) and the `tools/*.lock`
pins the Python path reads (for example `tools/ruff.lock`
through `CFG-002`) are not embedded in the binary and do not
come with this command; copy them by hand from the upstream
source repository and commit them where the check or `doctor`
needs them.

## Worked example: a Go repository (`--trigger git`)

```
aw-swe catalog init --root path/to/repo --trigger git
```

```
root: path/to/repo
version: 1.0.1
written: 7
  DEP-004 path/to/repo/rules/DEP-004.toml
  HYG-001 path/to/repo/rules/HYG-001.toml
  HYG-002 path/to/repo/rules/HYG-002.toml
  HYG-004 path/to/repo/rules/HYG-004.toml
  SCP-001 path/to/repo/rules/SCP-001.toml
  SCP-002 path/to/repo/rules/SCP-002.toml
  SCP-004 path/to/repo/rules/SCP-004.toml
unchanged: 0
conflicts: 0
```

Exit `0`. Commit the seven files; a later protected check whose
base is at or after that commit can load the applicable
`git`-trigger bindings. A base older than the vendoring commit
still has no `rules/` records and is still reported incomplete
— vendoring does not rewrite history.

## Worked example: adding Python later (`--only`)

Adding the first Python files to that repository, as a later
step:

```
aw-swe catalog init --root path/to/repo --only SUP-001,CFG-002 --json
```

```json
{
  "root": "path/to/repo",
  "version": "1.0.1",
  "written": [
    { "id": "SUP-001", "path": "path/to/repo/rules/SUP-001.toml" },
    { "id": "CFG-002", "path": "path/to/repo/rules/CFG-002.toml" }
  ],
  "unchanged": [],
  "conflicts": []
}
```

Exit `0`. This adds only the two named records; copy
`tools/ruff.lock` by hand from the upstream source repository
(the pin does not come with `catalog init`) and commit
`rules/` plus the pin together, so the next base carries every
record the Python path requires. Until that commit exists, a
protected check on a pair whose head adds Python files while
the base lacks the applicable records stays incomplete
(exit `2`) rather than borrowing the embedded catalog.

## Worked example: a conflict

Re-running after a hand edit to one vendored file, without
`--force`, keeps the edit and exits `1`:

```
root: path/to/repo
version: 1.0.1
written: 0
unchanged: 6
  DEP-004 path/to/repo/rules/DEP-004.toml
conflicts: 1
  HYG-001 path/to/repo/rules/HYG-001.toml
```

The remaining entries are reported as usual; only the differing
file is held back. Re-running with `--force` overwrites
`HYG-001.toml` with the embedded record (reported under
`written`) and exits `0`.
