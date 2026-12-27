# Opt-in Git post-commit signal

`post-commit` is a small, passive hook for a caller-owned pilot hook directory. It captures the commit OID once when Git invokes the hook and appends one bounded metadata record to `AW_SWE_GIT_SIGNAL_PATH`. The record contains an opaque repository fingerprint, an opaque worktree fingerprint, the symbolic HEAD ref (or `HEAD` for a detached checkout), the captured OID, and a `reconcile_required` hint. Unavailable identity fields are the literal `unknown` and make `completeness` `missing`; a complete record is still only `hints_only`.

The hook does not read the index or worktree, run a verifier, stage or change files, move refs, modify Git configuration, or start a daemon. It does not resolve HEAD again for an older record. It exits successfully when the signal path is unset or cannot be written, so signal delivery cannot change the commit outcome. Git post-commit hooks themselves also cannot undo a completed commit.

## Opt in safely

This repository does not install the hook, change `core.hooksPath`, or replace an existing hook. A pilot caller may copy it only into a hook directory owned by that caller and select the signal path outside the hook. Keep the output directory caller-owned and create it before enabling the hook. Do not point it at an existing user hook directory or overwrite a hook manager's entry point. On POSIX, set executable permission only on the caller-owned copy (for example, `chmod +x "$Hooks/post-commit"`); Git for Windows runs the hook through its shell.

If a checkout already has a hook manager and there is no documented, safe delegation point, leave this hook disabled and report the Git signal capability as unavailable. The adapter does not guess how to chain third-party hooks. Missing signals are not evidence that no Git change occurred.

At the caller's normal observation boundary, run the opt-in consumer with an explicitly trusted root and the caller-owned signal file:

```powershell
pwsh -NoProfile -File .\integrations\git\consume.ps1 `
  -Binary .\target\debug\aw-swe.exe -Root $TrustedRoot `
  -SignalPath $env:AW_SWE_GIT_SIGNAL_PATH
```

The consumer validates the bounded signal records against that caller-selected root, creates `ReconcileRequired` observer envelopes with `SnapshotState::Missing` (the hook did not capture a full snapshot), and sends one bounded `aw-swe observer batch` request. It does not infer a caller/work assignment or use a signal to choose the root. Its filtered output keeps each original commit OID and compares it with the fresh current HEAD as `matches_current_head`, `drift`, or `unavailable`; it also returns the observer's current Git views and explicit history/reconciliation gaps. A missing, invalid, mismatched, or oversized signal file still triggers a fresh observer boundary with a gap, never a fabricated commit OID.

The consumer is read-only and does not clear or rewrite the signal spool. The caller owns spool retention/rotation; if a bounded batch omits older signals, the consumer reports the gap and still reconciles the current Git views. The hook itself remains limited to one compact signal append; no verifier or full scan runs inside it.

## Native Windows fixture

Build the CLI and run the focused Windows Git fixture from the repository root:

```powershell
cargo build -p swe-cli --bin aw-swe
pwsh -NoProfile -File .\integrations\git\tests\post-commit-fixture.ps1 `
  -Binary .\target\debug\aw-swe.exe
```

The fixture creates and removes only a unique directory under `.tmp/m1-omp-pilot/`. It uses an empty Git template and a pilot-owned local `core.hooksPath`, never a user's hook directory or global/system configuration. It exercises the full hook → consumer → observer path, including a no-hook commit, a failing hook, commit A followed by checkout/commit B before consumption, signal append failure, missed-hook and shell-edit boundaries, and checkout movement. It asserts A's OID is retained while B is current, the consumer reports both captured/current relationships, and `ReconcileRequired` envelopes reach the existing endpoint. It compares fixture config, refs, index, default hook inventory, and pilot hook bytes around caller-created operations. It never saves fixture contents, command output, or raw paths. Passing `-EvidencePath <path>` writes only filtered signal and Git identity metadata to that caller-selected file.
