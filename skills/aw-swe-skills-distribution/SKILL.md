---
name: aw-swe-skills-distribution
description: Use when installing a skills bundle or reporting install drift — status proves only the last install's marker inventory, and an explicit wrong source installs nothing rather than falling back.
---

# Skills distribution — install, marker, drift

Non-binding guidance: no gate or verdict comes from this file;
`aw-swe skills install --help` and `aw-swe skills status --help` are
the authority for flags and exit codes.

## Bare install is offline and embedded

`aw-swe skills install` with no `--source` installs the default
bundle embedded in this binary, at this binary's version: no
source tree and no network needed, usable standalone. It writes
the payload files under `~/.agents/skills` (home resolved from
`HOME`, then `USERPROFILE`) and then the
`.aw-swe-skills.json` marker last, recording version and SHA-256
per file. An install writes only those payload files and that
marker — no roles, no config, nothing else.

```sh
aw-swe skills install; echo "exit=$?"
aw-swe skills status; echo "exit=$?"
```

## Explicit source: no fallback, ever

With `--source <dir>`, only that explicit local directory is
installed: it must hold `bundle.json` (version + relative payload
paths) plus the listed files, all staying inside source and
destination; a URL source is refused, not fetched. A missing or
invalid explicit source fails without installing anything, writes
no success marker, and **never falls back** to the embedded
default. Use an isolated home for trials; never test an install
against a real home directory.

## Status proves the marker, nothing more

`skills status` judges the installed directory against the marker
left by the **last** install: every marker-listed file is
rehashed as matched, edited, or missing. Files outside the marker
are not judged, and a missing/invalid marker is never clean.
Status never writes, reinstalls, or rewrites the marker — so it
proves only that last-install inventory, not where the payload
came from or that any role/skill was loaded.

Bundle and marker fields: `../aw-swe-schema/references/skills-marker.md`.

## Upgrading a home

A newer payload overwrites its own listed paths but does not
delete legacy files a previous payload installed; stale files
outside the new marker simply stop being judged. Remove legacy
files by hand after checking the new marker inventory.
