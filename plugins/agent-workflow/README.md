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
