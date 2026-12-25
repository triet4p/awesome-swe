# `aw-swe.lock` — catalog lock artifact

Source of truth: `crates/swe-app/src/catalog_lock.rs` (rendering,
digest, parsing, verification) and
`crates/swe-app/src/catalog_init.rs` (the writer). The lock is
written by `aw-swe catalog init` to `<root>/aw-swe.lock`, beside the
vendored `rules/` directory. It is a thin, offline, version-only
artifact: it records the catalog digest and the minimum Ruff version
(satisfied by that version or any newer one). It never fetches or
downloads anything and records no binary digest, so it catches a
too-old tool *version*, not a same-version binary swap.

The lock is protected input: once committed, editing `aw-swe.lock`
between base and head is a `CFG-001` protected drift like every other
protected file (see the check-report reference for how the outcome is
recorded).

## Format

Deterministic TOML v1: fixed key order, LF line endings, exactly one
trailing newline. The `aw_swe` version and the Ruff version are taken
from the running binary's embedded constants at write time; nothing
is probed from the environment when the lock is written.

### Lock file

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `schema` | integer | Yes | Must be `1`; any other value is malformed | Lock format version |
| `aw_swe` | string | Yes | Bare binary version, e.g. `"1.0.4"` (no leading `v`) | Version of the binary that wrote the lock |
| `catalog` | table | Yes | See Catalog section | The certified catalog inventory |
| `tools` | table | Yes | See Ruff tool section | Minimum tool versions |

### Catalog section

The `[catalog]` table:

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `digest` | string | Yes | Lowercase sha256 hex (64 digits) | Digest of the certified inventory (definition below) |
| `files` | integer | Yes | `>= 0` | Number of files in the certified inventory at write time |

### Ruff tool section

The `[tools.ruff]` table:

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `version` | string | Yes | Non-empty, no whitespace | Minimum Ruff version (`>=`) from the embedded constant; a newer observed Ruff satisfies it |

## Digest definition

The inventory is every regular file matching `rules/*.toml` directly
under the target root's `rules/` directory after `catalog init`:
symlinks, subdirectories, and non-`.toml` names are not inventory.
Each file is named by its repository-relative path `rules/<name>`.

The digest is the lowercase sha256 hex of the length-framed sequence
obtained by taking the files in byte-sorted order of their relative
paths and, for each file, feeding the hasher:

1. the path length as unsigned 64-bit little-endian,
2. the path bytes,
3. the content length as unsigned 64-bit little-endian,
4. the raw file contents.

Adding, removing, or changing any inventoried file changes the
digest. The empty inventory digests to the sha256 of nothing
(`e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`).
At check time the digest is recomputed from the committed blobs at
the base commit, never from checkout bytes (which line-ending or
filter rules could alter).

## Authority and no-fallback rules

- The lock is written only by a conflict-free `catalog init`
  (exit-0 path). A run with conflicts leaves an existing lock
  untouched, creates no new lock, and reports the lock as not
  updated. An existing `aw-swe.lock` whose bytes differ from the
  lock this run would generate is a conflict under the same
  `--force` semantics as a differing vendored file: without
  `--force` it is kept and the run exits `1`; with `--force` it is
  rewritten together with the vendored files. Re-running a clean
  init rewrites/regenerates the same deterministic bytes.
- In `check --protected-inputs` the lock is read at the **base**
  commit only. When a lock is present at the base, the expected Ruff
  version comes **only** from `[tools.ruff] version` in that lock.
  A malformed lock, a non-regular lock entry, or a missing
  `[tools.ruff]` version while Ruff applies makes the check
  incomplete (exit `2`) naming `aw-swe.lock` — it never falls back
  to `tools/ruff.lock`. When no lock is present at the base, the
  legacy `tools/ruff.lock` read is unchanged.
- The check recomputes the catalog digest from the committed blobs
  at the base; a mismatch against the lock at the base is incomplete
  (exit `2`) naming `aw-swe.lock` and both digests. A repository
  with no lock at the base gets no lock section in the report at
  all (the legacy report is byte-identical).
- `doctor` verifies the lock beside the catalog snapshot from the
  snapshot files themselves (a directory snapshot), never from
  fixture-replay results. The structured result is documented in
  the doctor-counters reference.
- Nothing reads a worktree catalog as a lock source, fetches from
  the network, or creates a commit.

## Status meanings

Check report `lock.status` (present only when the base carries a
lock): `matched` (catalog digest matches and, when both sides were
observed, the Ruff version satisfies the lock minimum, i.e.
observed `>=` expected), `mismatch` (catalog digest
differs, or the observed Ruff version is below the expected minimum), `invalid`
(the lock could not be used, e.g. malformed or missing digest;
`invalid` outranks `mismatch`). Fields that were inapplicable or
unobserved are absent, never fabricated.

Doctor `lock.status`: `matched` / `mismatch` / `invalid` as above,
plus `not_pinned` when the snapshot carries no lock at all.
`not_pinned` is a structured note only: it emits no diagnostic and
does not change the doctor exit code. `mismatch` and `invalid`
emit an error diagnostic (`lock-mismatch` / `lock-invalid`, path
`aw-swe.lock`) and a non-zero doctor exit.

## Worked example

A clean full `catalog init` at binary version `1.0.4` vendored 15
rule files and wrote this lock (from the catalog-init fixture; a second
clean init regenerated byte-identical bytes, and one changed byte
in a vendored file recomputed a different digest):

```toml
schema = 1
aw_swe = "1.0.4"

[catalog]
digest = "a6104ef612aaddb4caf7f12852be647f7c7588ea403f4b048244404c1827765a"
files = 15

[tools.ruff]
version = "0.11.13"
```

A subset init (e.g. `--trigger git`, 7 files) writes the same shape
with `files = 7` and the digest of exactly that 7-file inventory:
the lock certifies the inventory actually present after init, not
the whole embedded catalog.
