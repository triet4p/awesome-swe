# skills-pilot — versioned local bundle of three skills

An explicit local bundle for `aw-swe skills install --source`, carrying
exactly three skills adapted from the coding-agent-stacks (CAS) tree:

| Skill (installed path under `~/.agents/skills/`) | Pilot adaptation |
|---|---|
| `tester/SKILL.md` | Uses only predicates already bound in the target repository's committed policy (`SCP-001`/`SCP-004`, `DEP-004`, `HYG-001`/`HYG-002`/`HYG-004`, `TST-006`), judged by `aw-swe check`. No new heuristic; the upstream `check_repo.py` pre-check is not bundled and is not a gate. Stage choice and test meaningfulness stay non-binding judgement. |
| `implement-atomic-task/SKILL.md` (+ `references/_ARTIFACT_SUMMARY_TEMPLATE.md`, verbatim) | Authority stays with the caller: assignment, routing, review rounds, and any commit/checkpoint permission come from the brief, never from this skill. It orchestrates nothing and spawns nothing. Upstream orchestration references are not bundled; the caller supplies them when assigned. |
| `drawio-architecture-diagram/SKILL.md` | Reuses the one shared structural checker — the protocol-1 plugin in `../drawio/` (rule `DRAWIO-001`, duplicate `mxCell` id within one page). Layout, icons, rendering, and aesthetics remain non-binding guidance; the skill alone judges nothing. |

This bundle is **not** part of the binary's embedded default bundle (the
six rule-shaped files a bare `aw-swe skills install` writes) and changes
nothing about it. Installing this bundle writes only the four listed
payload files plus the `.aw-swe-skills.json` marker under the skills
directory of the home resolved from `HOME`, then `USERPROFILE`. It writes
no configuration and no role files, and it never touches a real home
unless you point it at one — use an isolated home for trials.

## Install and status

From a checkout of this repository:

```
aw-swe skills install --source plugins/coding-agent-stacks/skills-pilot
aw-swe skills status
```

- Install exits `0` on success and writes the marker last, recording the
  bundle version (`0.1.0`) and the SHA-256 of each installed file.
- Status exits `0` when every marker-listed file matches, `1` on drift
  (it names each edited or missing path), and never writes or reinstalls.
- An explicit `--source` never falls back: a missing or invalid source
  exits `2`, installs nothing, writes no marker, and does **not** install
  the embedded default instead.
- Files already in the skills directory that are not in this bundle are
  left untouched and never become managed skills. Status judges only the
  inventory of the last install recorded in the marker.

## References: bundled, external, dropped

Essential references resolve inside the bundle or name their external
source explicitly. Nothing here silently requires the other CAS skills.

- **Bundled:** `implement-atomic-task/references/_ARTIFACT_SUMMARY_TEMPLATE.md`
  (verbatim upstream; the pilot `implement-atomic-task` summary step links
  to it relatively). The `tester` testing discipline is restated in full
  inside `tester/SKILL.md`.
- **External, named, not bundled:** the upstream `testing.md` rule (source
  of the restated discipline; see provenance); the caller's
  documentation-sync and git rules and any assigned review/advisor
  procedure (supplied by the caller, per `implement-atomic-task`); the
  shared draw.io checker plugin in `../drawio/` of this repository
  (`aw-swe plugin test plugins/coding-agent-stacks/drawio`); draw.io
  Desktop for rendering (caller-provided tool).
- **Dropped from the pilot:** `tester/check_repo.py` (heuristic pre-check,
  not imported as a gate), the upstream full draw.io validator and its
  renderer/checklist/assets (the pilot uses the shared `DRAWIO-001`
  checker only; assets were not imported), and every other CAS skill and
  role (a later, separately approved expansion — not this pilot).

## Provenance

Upstream repository: `https://github.com/triet4p/coding-agent-stacks.git`,
pinned at commit `b353150759d3599f0fd15052870a4ac7e2a27881`. Digests below
are the SHA-256 of each upstream file at that pin (recomputed from the pin
and matched against the installed CAS copies). No `LICENSE`/`COPYING`
file exists in the upstream tree at the pin, so distribution of this
bundle rests on an explicit owner decision, not on a license file: the
repository owner, triet4p, expressly permits distributing the three
pilot payloads — `tester/SKILL.md`, `implement-atomic-task/SKILL.md`,
`drawio-architecture-diagram/SKILL.md` — plus
`implement-atomic-task/references/_ARTIFACT_SUMMARY_TEMPLATE.md`, taken
from pin `b353150759d3599f0fd15052870a4ac7e2a27881`. Decision date:
2026-12-16, relayed through Main, the coordinating agent.

| Upstream path (at the pin) | SHA-256 | Pilot disposition |
|---|---|---|
| `.agents/skills/tester/SKILL.md` | `fc72634ad6e17a7f40db3cd6b7cd178c8f3d51959c11776bcac90e096ce31fdf` | Adapted: discipline restated inline; bound-predicates-only section added; `check_repo.py` pre-check removed. |
| `.agents/skills/tester/check_repo.py` | `437efaa3c80ba9c2ba5effb2eb8ccb1a98a46c4fa566ae617eb94fbef727dba9` | **Not bundled** — heuristic, never a gate. |
| `.agents/rules/testing.md` | `f86c06decbd7777fc1b9f2f787eb0d9de45a6c709228d050778138b4cc871bc2` | Not bundled; discipline restated in `tester/SKILL.md`. |
| `.agents/skills/implement-atomic-task/SKILL.md` | `5bf94f302dc0a765003b42a979b4a2763ce099a2c79ae68d525cdc2a74b9db8c` | Adapted: caller owns routing/gates; orchestration references replaced by caller-supplied procedure; `tester` step points at the bundled skill. |
| `.agents/skills/implement-atomic-task/references/_ARTIFACT_SUMMARY_TEMPLATE.md` | `bbfc99cfebb7b5df3a5e4d7fb54b00066dfeb06b60e37fff645a86e936ec2caa` | Bundled verbatim. |
| `.agents/skills/drawio-architecture-diagram/SKILL.md` | `c4e507dd78c719b7291a8698edc4128f9f97cc7c13491c8615f60c0ac09b5f4c` | Adapted: structural judging delegated to the shared `../drawio/` checker (`DRAWIO-001`); renderer and checklist references replaced by external-source notes. |
| `.agents/skills/drawio-architecture-diagram/scripts/validate_drawio.py` | `1cb41a7b94a42997a4920b8e5902cdf03719a91bb60eb795c1d3a40dc00f4f93` | Not bundled; its page-loop entrypoint is the one already reused by the shared checker in `../drawio/` (see that README). |
| `.agents/skills/drawio-architecture-diagram/references/visual-quality-checklist.md` | `ab46eafc83eac4ea440b3f2faa78ccd8b577bad96417ce86bfb22c680bf2eed6` | Not bundled; operative checks restated as visual failure patterns in the pilot skill. |
| `.agents/skills/drawio-architecture-diagram/scripts/render_drawio.ps1` | `be4b59c8d0d8bc7342957d8d19bed17d668fe3b172a5e048714b6ad87093556d` | Not bundled; rendering is external draw.io Desktop QA. |

Kept, changed, dropped — in one line each: `tester` kept its stage/CI
guidance, changed to bound predicates only, dropped its heuristic script;
`implement-atomic-task` kept its implement/verify/record workflow and its
summary template verbatim, changed authority to the caller, dropped its
orchestration references; `drawio-architecture-diagram` kept its layout
and handoff guidance as non-binding advice, changed structural judging to
the shared checker, dropped the full validator, renderer, checklist, and
assets.
