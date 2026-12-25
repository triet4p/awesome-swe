# Check report JSON output

Source of truth: `crates/swe-model/src/lib.rs` (`Report`,
`Finding`, `Run`, `RunStatus`, `Verdict`, `LockSection`,
`GateResult`) and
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
| `lock` | LockSection | No (omitted when the base has no `aw-swe.lock`) | Present only when a lock is present at the base; see LockSection (the `aw-swe-lock.md` reference) | Lock verification recorded at the base |
| `gates` | GateResult[] | No (omitted unless `--gates`) | Declaration order; present (possibly `[]`, when the manifest is missing/invalid or the pair did not resolve) only under `check --protected-inputs --gates`; see GateResult (the `gates-manifest.md` reference) | Declared gate outcomes, one per manifest gate |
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

### LockSection

Present only when the base commit carries `aw-swe.lock`; a base
without a lock produces no `lock` key at all. Optional fields are
omitted when inapplicable or unobserved, never fabricated. The
lock format, digest definition, and authority rules are in the
`aw-swe-lock.md` reference.

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `status` | string | Yes | `matched` \| `mismatch` \| `invalid` | Overall outcome: catalog digest, plus observed-vs-expected-minimum Ruff version when both are present; `invalid` outranks `mismatch` |
| `catalog_expected` | string | No (omitted when absent) | Hex digest | Catalog digest recorded in the lock at the base |
| `catalog_actual` | string | No (omitted when absent) | Hex digest | Catalog digest recomputed from the committed blobs at the base |
| `ruff_expected` | string | No (omitted when absent) | — | Minimum Ruff version (`>=`) recorded in the lock; present only when Ruff was applicable to the pair |
| `ruff_observed` | string | No (omitted when absent) | — | Ruff version from the check's own Ruff probe; present only when a Ruff run actually observed one (never a second probe) |

### GateResult

One entry per declared gate, in manifest declaration order.
Present only under `check --protected-inputs --gates`; without the
flag there is no `gates` key. `status` is `pass`, `failed`, or
`incomplete`. `reason_code` is `ok` on pass, `exit_failed` when
the gate exited `1` outside `expect_exit`, and otherwise the
incomplete token (`missing_binary`, `spawn_failed`, `timeout`,
`unclassified_exit`, `pin_mismatch`, `invalid_argv0`,
`snapshot_failed`). Manifest fields, execution semantics, scrub,
and the trust warning are in the `gates-manifest.md` reference.

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `id` | string | Yes | — | Gate id from the manifest |
| `status` | string | Yes | `pass` \| `failed` \| `incomplete` | How the gate ended |
| `exit` | integer | Yes (null when none) | `null` when the gate produced no exit (missing, timed out, killed by signal, never ran) | Observed process exit code |
| `reason_code` | string | Yes | See above | Stable classification token (`ok` on pass) |
| `output_sha256` | string | Yes (null when never ran) | Hex digest; present only when the gate process actually ran, `null` when it never started (missing/invalid program, pin mismatch) | Digest of the scrubbed captured stdout+stderr; raw output is never recorded |
| `output_truncated` | boolean | Yes | — | True when either stream exceeded the 64 KiB retained cap |
| `duration_ms` | integer | Yes | `>= 0` | Wall time for this gate's handling (resolution, probe, materialization, execution, kill); the only field expected to differ between identical runs |

### RunStatus

| Value | Semantics |
|---|---|
| `completed` | Spawned, exited 0 or 1, and its payload was validated |
| `missing_tool` | No executable was found on `PATH` |
| `version_mismatch` | The executable on `PATH` is below the minimum version |
| `failed` | The tool was probed, but the run itself failed |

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
