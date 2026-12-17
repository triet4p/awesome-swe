# roles — eight OMP role files (separate opt-in, not a skills bundle)

The eight role cards from the coding-agent-stacks (CAS) tree at pin
`b353150759d3599f0fd15052870a4ac7e2a27881`, bundled verbatim. These are **not** installed by
`aw-swe skills install` (which writes only under `~/.agents/skills/`)
and installing the skills bundle never writes them. Loading a role
is a separate opt-in step: copy the wanted files yourself into
`<home>/.omp/agent/agents/` — the discovery path OMP uses for user
roles (see the upstream README's installed-paths table) — inside a
home you control, for example an isolated trial home:

```
cp plugins/coding-agent-stacks/roles/*.md <trial-home>/.omp/agent/agents/
```

No preset configuration is included or replaced by this directory:
there is no `config.yml` here, and copying a role file changes no
routing, model, or permission setting. Role files carry their
upstream frontmatter (name and description) verbatim; whether and
how OMP selects a role for a dispatch remains the caller's routing
decision. Copying these files does not by itself run any role.

## Provenance

Upstream repository: `https://github.com/triet4p/coding-agent-stacks.git`, pinned at commit `b353150759d3599f0fd15052870a4ac7e2a27881`.
Digests are the SHA-256 of each upstream file at that pin; the copies
here are byte-identical (`role-verbatim`).

**Distribution rights.** No `LICENSE`/`COPYING` file exists in the
upstream tree at the pin. The owner's 2026-12-16 decision covers
only the pilot payloads listed in `../skills-pilot/README.md`; these
role files are **not** covered by it — their distribution status is
unconfirmed pending a separate owner decision. Local
worktree/evidence material only until then.

| Upstream path (at the pin) | SHA-256 | Pack path | Disposition |
|---|---|---|---|
| `.omp/agent/agents/advisor.md` | `6d6820af9a1048c8c7827a2930c805851e4048b67f91cd14805944f3af5d4570` | `roles/advisor.md` | role-verbatim |
| `.omp/agent/agents/deep-reviewer.md` | `c6131c57e2d6380065fc5efc338c6c4ff0a661447ea87f3f8784468a63330623` | `roles/deep-reviewer.md` | role-verbatim |
| `.omp/agent/agents/designer.md` | `2b78642f56ddf08becda7cbc890c4ede61763c393fa98d9065be00da9b2fcc20` | `roles/designer.md` | role-verbatim |
| `.omp/agent/agents/evidence-reviewer.md` | `841d716f3273cee8c664e78fb7cd14e27d9b8e6c8056890deb1ab2889cc286fc` | `roles/evidence-reviewer.md` | role-verbatim |
| `.omp/agent/agents/operator.md` | `857a90f6e72e75d52c03d0563bf89be87c31fa7095ff9442a112f1f11d969a89` | `roles/operator.md` | role-verbatim |
| `.omp/agent/agents/plan.md` | `3f181f985bb2ddf6cfc8a5bf7f8623d90246bf524566059aca7013fd1aa40b56` | `roles/plan.md` | role-verbatim |
| `.omp/agent/agents/researcher.md` | `4b796553dc46c692cd72d57e2e8c1e224da5fa62995721af72e1049adb52e078` | `roles/researcher.md` | role-verbatim |
| `.omp/agent/agents/worker.md` | `48d946efc3983f73855727734a55b092a677edde409095a752427ab1f324e290` | `roles/worker.md` | role-verbatim |
