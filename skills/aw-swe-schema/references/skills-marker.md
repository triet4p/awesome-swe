# Skills bundle manifest and install marker

Source of truth: `crates/swe-app/src/skills.rs`
(`BundleManifest`, `Marker`, `MarkerFile`, `BUNDLE_MANIFEST_FILE`,
`MARKER_FILE = ".aw-swe-skills.json"`, `Marker::validate`) and
`crates/swe-app/src/skills/status.rs` (`StatusOutcome`,
`StatusReport`). The embedded default bundle is listed in
`crates/swe-app/src/skills/default_bundle.rs`; an explicit
`--source <dir>` bundle carries its own `bundle.json`.

Unknown-field semantics: both JSON structs are
`deny_unknown_fields`. The marker is validated at a single
site: non-blank version, non-empty strictly sorted inventory
of normalized bundle-relative paths, and lowercase 64-hex
SHA-256 digests; anything else is an invalid marker, never a
clean install. The bundle manifest likewise requires a
non-empty version and a non-empty, duplicate-free inventory
of in-root paths; a wrong explicit source installs nothing
and never falls back to the embedded default.

Install semantics: files are written under
`<home>/.agents/skills/`, and the marker
`~/.agents/skills/.aw-swe-skills.json` is written **last**,
after every payload file, so a marker never claims files
that were not written. Files outside the bundle are
preserved untouched; reinstalling another source rewrites
the marker to that source.

Status semantics/exit codes: clean = every recorded file's
bytes hash to the marker (exit `0`); drifted = marker valid
but a recorded file differs or is gone (exit `1`, paths
listed as `edited:`/`missing:`); missing or invalid marker
is a first-class non-clean outcome (never reported clean).

### BundleManifest (`bundle.json`, explicit `--source`)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `version` | string | Yes | Non-blank (trimmed non-empty) | Bundle version recorded into the marker; never borrowed from a default |
| `files` | string[] | Yes | Non-empty; each normalized bundle-relative, no duplicates, no reserved names (`.aw-swe-skills.json`, `bundle.json` at root) | Bundle-relative payload paths, `/` separators |

### Marker (`.aw-swe-skills.json`)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `version` | string | Yes | Non-blank | Version of the install that wrote the marker (default bundle: the binary version, currently `1.0.0`) |
| `files` | MarkerFile[] | Yes | Non-empty; strictly sorted ascending by `path`; no repeats | Installed inventory with digests |

### MarkerFile

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `path` | string | Yes | Normalized bundle-relative path (exact `/` form; must equal its normalized display form); strictly ascending across the list | Path relative to the installed skills directory |
| `sha256` | string | Yes | Exactly 64 lowercase hex chars | SHA-256 of the exact installed bytes |

### StatusOutcome (internal result behind `skills status`)

| Value | Semantics |
|---|---|
| `Clean(StatusReport)` | Every recorded file matches the marker (exit `0`) |
| `Drifted(StatusReport)` | Marker valid, recorded files differ or are gone (exit `1`) |
| `MarkerMissing` | No marker exists in the skills directory (non-clean) |
| `MarkerInvalid` | Marker exists but cannot be read or fails validation (non-clean) |

### StatusReport

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `version` | string | Yes | From the marker | Bundle version recorded in the marker |
| `matched` | string[] | Yes | — | Recorded paths whose bytes still hash to the recorded digest |
| `edited` | string[] | Yes | — | Recorded paths whose bytes differ, or that no longer resolve to a regular file inside the directory |
| `missing` | string[] | Yes | — | Recorded paths that are gone |

## Worked example

`bundle.json` in an explicit source directory:

```json
{
  "version": "1.0.0",
  "files": [
    "aw-swe-cli/SKILL.md",
    "aw-swe-check/SKILL.md"
  ]
}
```

Installed marker `~/.agents/skills/.aw-swe-skills.json`
(digests abbreviated to 64 hex chars in real installs;
written last):

```json
{
  "version": "1.0.0",
  "files": [
    {
      "path": "aw-swe-check/SKILL.md",
      "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
    },
    {
      "path": "aw-swe-cli/SKILL.md",
      "sha256": "1111111111111111111111111111111111111111111111111111111111111111"
    }
  ]
}
```
