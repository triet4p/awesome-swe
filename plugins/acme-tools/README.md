# acme-tools — sample project plugin

A worked example of a project-owned convention running as a
protocol-1 plugin. It is sample data, not part of the host: the
host never imports from this directory, and deleting it changes
nothing about the host build.

The convention (from the fictional `acme/agent` repository):

- every tool is declared with `@tool(name="...")` under
  `acme/tools/`,
- the name is unique in the repository,
- the name is registered in `TOOLS` (`acme/tools/__init__.py`),
- the name is documented in `docs/tools.md`.

## Layout

```
plugins/acme-tools/
├─ plugin.toml          manifest: name, protocol, command, rules, applies
├─ rules/
│  ├─ LOCAL-001.toml    duplicate tool name
│  ├─ LOCAL-002.toml    tool not registered in TOOLS
│  └─ LOCAL-003.toml    tool missing from docs/tools.md
├─ checks.py            the checks; stdlib only, reads the context on stdin
├─ fixtures/
│  └─ LOCAL-00x/{red,green}/   a minimal project tree per rule
└─ template-v1/         one frozen minimal protocol-1 plugin for replay
```

`applies` covers the whole contract surface (`acme/tools/**` and
`docs/tools.md`), so a registry-only or docs-only edit still runs
the matching rule. Rule ids are namespaced by the host as
`local/acme-tools/LOCAL-001` and so on; the sample never emits a
bare catalog id.

Uniqueness is repository-wide: `checks.py` collects declarations
from the whole `acme/tools/` tree in the repository named by the
host context, so a new declaration colliding with an unchanged
sibling file still fires `LOCAL-001` with both sites as locations.
Everything else about scheduling stays with the host: it decides
which files are offered, what severity binds, and what verdict
the findings mean.

## Fixture trees

Each `fixtures/LOCAL-00x/green/` tree is the same clean project
(two tools, registered and documented). Each `red/` tree differs
from its `green/` tree in exactly one file, isolating one rule:

| Rule | Red delta |
|---|---|
| `LOCAL-001` | `acme/tools/fetch.py` renames `page_fetch` to `web_search`, duplicating the unchanged `web.py` declaration |
| `LOCAL-002` | `acme/tools/__init__.py` drops the `page_fetch` registration |
| `LOCAL-003` | `docs/tools.md` drops the `page_fetch` line |

To run the sample against a project, copy this directory to
`.swe/plugins/acme-tools/` in that project and commit it there;
the host then loads the manifest, rules, and code from the base
snapshot like any other protected input.

## Frozen template

`template-v1/` is one independent, checked-in protocol-1 plugin
that does nothing but answer a completed run. It exists so replay
can run an old plugin against a new host from a frozen copy
instead of generating a template at test time. Treat it as
read-only: a new protocol major gets a new template directory.
