# Plugin result JSON (plugin → host)

Source of truth: `crates/swe-verifier/src/wire.rs`
(`PluginResult`, `PluginFinding`, `PluginLocation`,
`PluginEvidence`, `PluginRemediation`, `PluginRun`,
`PluginSeverity`, `PluginRunStatus`; `parse_result` /
`validate_result`), judged by
`crates/swe-app/src/protected_inputs/plugin_lifecycle.rs`
(protected checks) and
`crates/swe-app/src/protected_inputs/plugin_test.rs`
(`plugin test`). Machine-readable twin:
`schema/result.schema.json` in this repository; worked
plugin: `plugins/acme-tools`.

Shape warning: the result is a JSON **object**
`{ "findings": [...], "runs": [...] }` — both keys required.
A bare top-level array (an old shorthand seen in issue #7
discussions) is not this format and is rejected; `schema/`
and the wire parser agree on the object form.

Unknown-field semantics: unknown fields anywhere in the
result become `unknown-field` **warnings** alongside an
accepted value. Missing/mistyped required fields and invalid
values are `plugin-output-invalid` errors and reject the
result whole. A result with only warnings is accepted.

Rule ids: every `rule` value is namespaced
`local/<plugin>/<rule>` — literal `local`, a valid plugin
name, and one rule segment. The host accepts findings/runs
only for rules the plugin declared; undeclared ids make the
turn fail (`plugin-undeclared-rule`).

Covered/expected semantics (host-derived, per declared rule):

- **Expected set**: offered paths (`ctx.files` keys) the
  rule record itself applies to — inside `applies.include`
  and outside `applies.exclude` (`expected_paths` /
  `expected_for` in `plugin_lifecycle.rs`). Coverage is
  judged against this set, not against the whole change.
- **Completed** run: `covered` must be duplicate-free, a
  subset of the offered files, and a superset of the
  expected set; otherwise the run fails as
  `plugin-coverage-invalid` ("completed run did not cover:
  …"). Targets recorded by the host are the sorted
  `covered` paths.
- **Plugin test green turn**: the green fixture tree runs
  with an empty changed set, so the expected set there is
  whatever the green tree offers; the rule must not fire.
- **Skipped** run: `reason` non-empty, `covered` empty, and
  the plugin must emit no findings for that rule (findings
  for a skipped rule fail the turn). A skipped rule with a
  non-empty expected set blocks when its binding is required.
- **Timeout** run (plugin-reported): no coverage claim is
  checked; a required bound rule adds `plugin-timeout`.
- A bound rule with **no** run record is the host's
  `required-run-missing` case, not a silent pass; duplicate
  run records for one rule also fail the turn.
- In `plugin test`, both turns must canonicalize identically
  across two fresh copies, every declared rule must complete
  in every turn, and the fixture tree is snapshotted around
  each spawn.

### PluginResult

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `findings` | PluginFinding[] | Yes | — | Findings for declared rules only |
| `runs` | PluginRun[] | Yes | One run record per attempted rule; duplicates fail | One run record per attempted rule |

### PluginFinding

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `rule` | string | Yes | `local/<plugin>/<rule>` | Namespaced rule id |
| `severity` | enum | Yes | `error` \| `warning` \| `advisory` | Proposed severity only; the host overrides it from the rule record and policy, so a low proposal cannot lower a blocking rule |
| `locations` | PluginLocation[] | Yes | Non-empty | Places the finding was measured |
| `message` | string | Yes | Non-empty after trimming | What is wrong, in one message |
| `evidence` | PluginEvidence | Yes | Both texts non-empty | Measured versus expected, as evidence |
| `remediation` | PluginRemediation | Yes | Both texts non-empty | How to fix it and how to re-check |

### PluginSeverity

| Value | Semantics |
|---|---|
| `error` | Proposed error severity |
| `warning` | Proposed warning severity |
| `advisory` | Proposed advisory severity; never blocks on its own in the host model |

### PluginLocation

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `role` | string | Yes | Non-empty after trimming | Anchor role, e.g. `primary` |
| `path` | string | Yes | Repository-relative; no leading `/`, `\`, `:`, or empty/`.`/`..` segments | Path the finding was measured at, `/` separators |
| `span` | integer[2] | Yes | 1-based inclusive `[first, last]`; `first >= 1` and `last >= first` | Line span in the checked content |

### PluginEvidence

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `observed` | string | Yes | Non-empty after trimming | What was measured |
| `expected` | string | Yes | Non-empty after trimming | What was expected |

### PluginRemediation

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `action` | string | Yes | Non-empty after trimming | What to change |
| `verify` | string | Yes | Non-empty after trimming | How to verify the change |

### PluginRun

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `rule` | string | Yes | `local/<plugin>/<rule>` | Namespaced rule id |
| `status` | enum | Yes | `completed` \| `skipped` \| `timeout` | How the run ended |
| `reason` | string \| null | Yes | `completed`: must be null/absent. `skipped`: non-empty required. `timeout`: free text | Why a non-completed run ended that way; null when completed |
| `covered` | string[] | Yes | Repository-relative paths; `skipped`: must be empty | Paths actually covered; judged against the expected set above |

### PluginRunStatus

| Value | Semantics |
|---|---|
| `completed` | The rule ran over its expected set |
| `skipped` | The rule deliberately did not run; `reason` required, `covered` empty |
| `timeout` | The plugin reports it ran out of budget for this rule |

## Worked example

```json
{
  "findings": [
    {
      "rule": "local/acme-tools/LOCAL-001",
      "severity": "error",
      "locations": [
        { "role": "primary", "path": "acme/tools/alpha.py", "span": [3, 3] }
      ],
      "message": "duplicate @tool name 'alpha'",
      "evidence": { "observed": "name declared twice", "expected": "name declared once" },
      "remediation": {
        "action": "rename or remove one declaration",
        "verify": "aw-swe plugin test plugins/acme-tools"
      }
    }
  ],
  "runs": [
    {
      "rule": "local/acme-tools/LOCAL-001",
      "status": "completed",
      "reason": null,
      "covered": ["acme/tools/alpha.py"]
    }
  ]
}
```
