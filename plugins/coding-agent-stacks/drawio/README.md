# drawio — protocol-1 plugin: duplicate cell id within one page

A one-predicate project plugin in the protocol-1 sample family
(see `plugins/acme-tools/` for the worked example). It is sample
data, not part of the host: the host never imports from this
directory, and deleting it changes nothing about the host build.
Nothing here is active in this repository's protected check — the
plugin earns trust only when a project copies this directory to
`.swe/plugins/drawio/` and commits it there, so the host loads
its manifest, rules, and code from the base snapshot.

## The predicate

`DRAWIO-001` (namespaced by the host as `local/drawio/DRAWIO-001`)
checks exactly one thing over the offered `.drawio` files:

- within a single diagram page, an `mxCell` id appears at most
  once — a repeat on the same page is a blocker naming the file,
  the page, and the cell id;
- the same id on **different** pages is allowed (every draw.io
  page normally repeats the reserved `0`/`1` layer cells).

The checker judges only the host-offered set (`ctx.files`): the
protected host offers changed paths matching `applies`, so a
green verdict is always earned by a changed diagram that was
actually read. An unchanged diagram is out of scope, not a pass
record for this predicate.

Input the predicate cannot judge is **incomplete, never clean**:
unparseable XML, a non-`mxfile` root, compressed or otherwise
non-editable source (`compressed` other than `"false"`, or a
page without an editable `mxGraphModel`/graph `root`), a file
with no pages, or a cell without an `id` makes the run
`skipped` with a reason naming the file and cause. The host
turns a skipped required run over offered paths into verdict
`2`, so broken input can never masquerade as a pass, and valid
findings from other rules still stand.

## Layout

```
plugins/coding-agent-stacks/drawio/
├─ plugin.toml              manifest: name, protocol, command, rules, applies
├─ rules/
│  └─ DRAWIO-001.toml       the single rule record
├─ checks.py                the checker; stdlib only, protocol-1 stdin/stdout
└─ fixtures/
   └─ DRAWIO-001/{green,red}/docs/architecture.drawio
```

The red tree differs from the green tree by one cell id
(`db` → `api` on the `system` page), isolating the predicate:
green repeats `api` only across pages; red repeats it within
the `system` page.

## Provenance of the reused checker entrypoint

The per-page cell scan is adapted from the draw.io architecture
skill validator in the coding-agent-stacks (CAS) stack — the
one shared checker entrypoint for draw.io sources, not a
second convention:

| Field | Value |
|---|---|
| Upstream repository | `https://github.com/triet4p/coding-agent-stacks.git` |
| Upstream commit | `b353150759d3599f0fd15052870a4ac7e2a27881` |
| Upstream path | `.agents/skills/drawio-architecture-diagram/scripts/validate_drawio.py` |
| Upstream entrypoint reused | `validate()` page loop and per-page cell-id collection, upstream lines 95–120 |
| Upstream file SHA-256 (at the pin) | `1cb41a7b94a42997a4920b8e5902cdf03719a91bb60eb795c1d3a40dc00f4f93` |
| Distribution terms observed | No `LICENSE`/`COPYING` file exists in the upstream tree at the pin; no license terms are asserted by this copy. Both repositories share the same owner; the checkpoint owner confirms distribution rights before any wider release. |

What was kept, changed, and dropped:

- **Kept** — the page loop shape: iterate `diagram` pages, find
  the editable `mxGraphModel`/`root`, collect direct `mxCell`
  children into a **per-page** id map; plus the upstream
  prerequisites that a source-controlled diagram is an
  `<mxfile>` with `compressed="false"` and editable pages.
- **Changed** — upstream reports structural problems as error
  findings; here a file that cannot be judged under the
  predicate makes the required run incomplete (`skipped`)
  instead, so it can never read as clean. Upstream's file-path
  CLI becomes the protocol-1 stdin-context/stdout-result plugin
  contract, judging only host-offered files.
- **Dropped** — every other upstream check (geometry, overlap,
  image, style, and text-layout issues). This plugin carries
  exactly one predicate by design; the full validator remains
  the interactive skill tool, not a gate.

## Running it

Author-test the pack locally (runs this directory's code with
your own permissions; earns no protected trust):

```
aw-swe plugin test plugins/coding-agent-stacks/drawio
```

To use it in a project, copy this directory to
`.swe/plugins/drawio/` in that project and commit it there. The
protected host then executes the base bytes; a head that
rewrites the plugin still runs the base checker and records the
drift as `CFG-001`.
