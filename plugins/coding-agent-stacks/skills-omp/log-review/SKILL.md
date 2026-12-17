---
name: log-review
description: Use when you have an observation about a working flow or any agent skill — friction, a missed rule, a confusing trigger, or a suggested change. Records it as one file per issue under the global ~/.agents/reviews/ so flow problems accumulate as reviewable evidence instead of chat that scrolls away.
---

# Log Review Skill

## Purpose

Record observations about working flows and agent skills in the global `~/.agents/reviews/` directory, one file per issue, so recurring friction gets fixed instead of re-discovered.

## When to use

Use this skill whenever:
- A skill's trigger, rule, or reference misled you or was missed in a live session.
- A workflow step felt redundant, ambiguous, or contradicted another rule.
- You have a concrete suggestion for a flow or skill change.
- The user asks you to note something about how the agents work.

Do **not** log one-off task content (that belongs in the task's own records) — only observations about the flows and skills themselves.

## Workflow

### 1. Identify the issue

Capture:
- Which flow or skill, and which part of it (the more specific the scope, the better).
- What actually happened (the observable behavior).
- What you expected instead (the desired behavior).

### 2. Write the file

Create the global `~/.agents/reviews/` directory if it does not exist. Before writing, list the directory and check for the same issue; if it exists, correct its metadata instead of writing a duplicate. Reviews are global across projects so patterns spanning repositories stay in one place. Never delete a review file.

**Filename:** `<agent>-<project>-YY_MM_DD_HH_MM_SS.md` where `<agent>` is the coding agent that observed the issue (`omp`, `codex`, `gemini`, `claude`, …), lowercased; `<project>` is a short lowercase slug of the repository or project name (no spaces, e.g. `coding-agent-stacks`); and the timestamp is when the issue was observed (local time of the session).

Example: `omp-coding-agent-stacks-26_12_07_10_30_00.md`

**File format:**

```markdown
From: <agent that observed the issue>
Datetime: <YYYY-MM-DD HH:MM:SS, local time of the session>
Project: <repository or project name, matching the <project> slug in the filename>
Session: <session or attempt identifier, if known; otherwise `unknown`>
Scope: <which flow/skill and which part of it, as specific as possible>
Detail: <what actually happened>
Expected: <the desired behavior>
```

### 3. Rules for writing reviews

- **From:** The observing agent, not the agent being reviewed.
- **Session:** Make a best-effort attempt (session ID, attempt ID, or task reference); write `unknown` rather than guessing.
- **Scope:** Name the exact skill and section — "omp-subagent-flows skill, progress-timer probe wording" not "the flow".
- **Detail:** Describe what you observed — the concrete behavior, message, or outcome. One issue per file; split distinct observations.
- **Expected:** Describe the behavior you wanted, concretely enough that a future edit can implement it — not generic wishes.
- Detail, Scope and Expected are immutable once written. Metadata fields (From, Datetime, Project, Session) may be corrected, but only with user-supplied values — never invent them. If an issue is later fixed, leave the review file in place.
