---
name: aw-swe-plugin
description: Use when testing a plugin as its author with `plugin test` — plugin code runs as trusted local code, so this test is not a sandbox and never makes untrusted code safe.
---

# aw-swe plugin test — author check, trusted code

Non-binding guidance: no gate or verdict comes from this file;
`aw-swe plugin test --help` is the authority for flags and exit codes.

## What `plugin test` does

Rule ids are namespaced `local/<plugin>/<rule>`; fixture paths lie
inside `fixtures/<rule-id>/`, and the covered rule must not fire on green.

`plugin test <dir>` runs the plugin on fixture-local scenarios:
each declared rule's green/red fixture trees, or one empty
scenario when no rule declares complete fixtures. Every scenario
runs twice and must produce the same result; output is validated
with the same host rules as the protected check (declared rules
only, completed coverage, manifest timeout), the rule under test
must not fire on its green tree, and any file the plugin creates,
modifies, or deletes inside the fixture tree fails the test.

```sh
aw-swe plugin test <plugin-dir>; echo "exit=$?"
```

Exits: `0` valid; `1` the plugin failed an author check (invalid
output, incomplete or duplicate run, timeout, nondeterminism,
fixture write, green-tree finding); `2` usage or setup failure.
Set `base` deliberately when the same plugin runs under `check`:
base-declared plugins run under their declared timeouts, and a
head-only plugin declares nothing.

Schema: `../aw-swe-schema/references/plugin-manifest.md`,
`../aw-swe-schema/references/rule-record.md`,
`../aw-swe-schema/references/plugin-context.md`, and
`../aw-swe-schema/references/plugin-result.md`.
Worked example plugin: `plugins/acme-tools` in the repo.

## The trust boundary — say it plainly

- `plugin test` is **not a sandbox**: the plugin runs as trusted
  local code. I/O outside the fixture tree is neither observed
  nor blocked, so only test plugins you already trust to execute.
- Writes inside the fixture tree are refused by failure (above);
  the plugin directory itself is never modified. That is an
  author-check rule, not isolation from the rest of the system.
- Passing `plugin test` proves author-check validity on those
  scenarios only; it does not prove the plugin safe to run.
