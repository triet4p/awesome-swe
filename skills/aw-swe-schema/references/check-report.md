# Check report JSON output

Source of truth: `crates/swe-model/src/lib.rs` (`Report`,
`Finding`, `Run`, `RunStatus`, `Verdict`) and
`crates/swe-model/src/counters.rs` (`RuleCounters`, see the
doctor-counters reference in this skill folder for its field
table). The CLI merges counters in
`report_json` (`crates/swe-cli/src/main.rs`).

This is serialize-only output: consumers read it, they do
not feed it back. Optional fields are omitted when absent
(`skip_serializing_if`). The model `Report` itself has no
`counters` field; `check --json` / `scope check --json` /
protected reports merge a top-level `counters` array into
the serialized report, and disposition counters inside rows
stay absent unless evidenced (never fabricated).

Exit code = verdict: the process exit code is the numeric
`verdict` (`0` pass, `1` blocked, `2` incomplete), except
usage errors, which exit `2` before any report exists. A
JSON formatting failure also exits `2`.

### Report

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `base` | string | No (omitted when unresolved) | Full commit OID when present | Resolved base commit |
| `head` | string | No (omitted when unresolved) | Full commit OID when present | Resolved head commit |
| `verdict` | integer | Yes | `0` \| `1` \| `2` | `0` pass (every required run completed, nothing blocked), `1` blocked (completed, but findings block), `2` incomplete (precondition missing or a required run did not complete) |
| `findings` | Finding[] | Yes | — | Findings from built-in predicates and native tools (and plugin findings mapped by the host) |
| `runs` | Run[] | Yes | — | One record per tool/plugin execution |
| `reason` | string | No (omitted when absent) | Present when the check could not complete | Why the check could not complete |
| `counters` | RuleCounters[] | Merged by CLI `--json` only | Not a model field; rows omit disposition counters unless evidenced | Per-rule counters merged into the JSON output |

### Finding

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `rule_id` | string | Yes | — | Rule that fired (namespaced `local/<plugin>/<rule>` for plugin findings) |
| `severity` | string | Yes | — | Finding severity from the record/binding; `advisory` is reported but never blocks on its own, every other severity blocks when all required runs completed |
| `path` | string | Yes | Repository-relative, `/` separators | File the finding locates |
| `line` | integer | Yes | `>= 1` (1-based) | Line in the checked (head) content |
| `column` | integer | Yes | `>= 1` (1-based) | Column in the checked (head) content |
| `message` | string | Yes | — | Finding message |

### Run

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `tool` | string | Yes | — | Tool name, e.g. `ruff`, or the namespaced plugin rule id |
| `required` | boolean | Yes | — | Whether this run must complete for the check to pass |
| `status` | enum | Yes | `completed` \| `missing_tool` \| `version_mismatch` \| `failed` | How the run ended |
| `rules` | string[] | Yes | — | Native rule codes selected for the run |
| `targets` | string[] | Yes | Repository-relative, `/` separators; empty when the run did not complete | Paths actually checked |
| `requested` | string[] | No (omitted when empty) | — | Paths the run was asked to check, when that differs from what it covered |
| `unsupported` | string[] | No (omitted when empty) | — | Requested paths the run could not cover under its bound form or scope |
| `version` | string | No (omitted when absent) | — | Observed tool version, when one was read |
| `native_exit` | integer | No (omitted when absent) | — | Native process exit code, when the process exited |
| `reason` | string | No (omitted when absent) | — | Why the run did not complete, when it did not |

### RunStatus

| Value | Semantics |
|---|---|
| `completed` | Spawned, exited 0 or 1, and its payload was validated |
| `missing_tool` | No executable was found on `PATH` |
| `version_mismatch` | The executable on `PATH` is not the pinned version |
| `failed` | The pinned tool was probed, but the run itself failed |

## Worked example

```json
{
  "base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "head": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "verdict": 0,
  "findings": [],
  "runs": [
    {
      "tool": "ruff",
      "required": true,
      "status": "completed",
      "rules": ["F401"],
      "targets": ["src/example.py"]
    }
  ],
  "counters": [
    { "rule_id": "SUP-001", "project": "example", "rule_version": "1",
      "applicable": 1, "executed": 1, "fired": 0 }
  ]
}
```
