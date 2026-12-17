---
name: codebase-learn-and-docs
description: >-
  Structured workflow to explore, understand, and document any unfamiliar codebase
  from business rationale down to verified source paths, interactive UML diagrams,
  and a publishable static HTML documentation site. Use when a user wants to
  re-learn a repository, trace end-to-end execution flows, build `docs/learn/`
  study notes and UML diagrams, or transform those findings into a cohesive,
  storytelling-driven static docs site (`docs/site/`).
---

# Codebase Learn & Docs Workflow

Use this skill to guide a user (or yourself) through **re-learning any unfamiliar codebase systematically** and turning those verified findings into **interactive UML diagrams**, **stage-by-stage walkthrough notes (`docs/learn/`)**, and optionally a **publishable static HTML documentation site (`docs/site/`)** rich in overview and storytelling.

## Core Principles

1. **Read Real Code Before Explaining:** Never infer behavior from folder names, old docs, or memory. Search for actual call sites, read relevant line ranges, and cite exact `file:line` anchors.
2. **Identify Traps Early:** Before drawing architecture, check what actually builds and runs versus legacy scripts, empty `.gitkeep` scaffolds, or unused container configs.
3. **Business "Why" First → Vertical Code Trace → Engineering Takeaways:**
   - Start every topic with *why this capability/constraint exists in the domain*.
   - Trace the vertical execution path across layers (Entry/UI → Boundary/Validation → Domain/Core → Persistence/Side Effects).
   - Highlight only genuinely reusable engineering patterns (idempotency, optimistic concurrency, fail-closed checks, coordinate normalization, write fences, append-only audits)—skip routine boilerplate.
4. **Adapt Templates, Never Force a Rigid Mold:** Every repository has different complexity centers. Choose or combine discovery lenses from [learning-templates.md](./references/learning-templates.md) instead of applying hardcoded stages blindly.
5. **Preserve Storytelling When Publishing (`docs/site/`):** Deep technical traces must sit inside a clear narrative arc (*Overview → Storytelling hook → Interactive UML maps → Stage walkthroughs → Quick Reference*).

---

## Workflow Phases

### Phase 0 — Repository Orientation & Grounding

1. Read top-level manifests and docs (`README*`, `package.json`, `pyproject.toml`, `Cargo.toml`, `pom.xml`, `build.gradle`, CI workflows).
2. Map real runnable entrypoints vs placeholders:
   - List source trees and verify whether candidate directories contain real code or only placeholders (e.g., `.gitkeep`, deprecated scripts).
   - Confirm active runtime topology (single binary, monorepo services, browser + API, CLI, worker queues, etc.).
3. Identify the project's **primary value loop** (the single most important end-to-end user or data journey).

### Phase 1 — Two-Dimensional Static Anchor (`docs/learn/`)

Establish a visual + roadmap workspace in `docs/learn/` before diving into details:

1. **Use Case / Capability Map (`use-case-diagram.html`):** Adapt [use-case-diagram.html](./resources/uml-templates/use-case-diagram.html) to show real Actors/Callers, Subsystems, `<<include>>` / `<<extend>>` relationships, and click-to-inspect source anchor metadata.
2. **Component / Runtime Architecture (`architecture-diagram.html`):** Adapt [component-diagram.html](./resources/uml-templates/component-diagram.html) to show actual running processes, protocols/ports, datastores, write-ownership boundaries, and explicit callouts for decoy/placeholder paths.
3. **Adaptive Stage Roadmap (`docs/learn/README.md`):** Consult [learning-templates.md](./references/learning-templates.md) to break the codebase into 3–6 progressive stages ordered **from core deterministic path outward to peripheral integrations & operations**, with clear learning questions and code entrypoints per stage.

### Phase 2 — Vertical-Slice Deep Dives (`docs/learn/stage-<N>-notes.md`)

Work through the stages interactively with the user (one flow at a time, or across stages if requested):

1. For each flow/topic:
   - Read the actual implementation files from entry boundary down to storage/output.
   - Explain clearly in the user's preferred language: **Why it exists → Step-by-step code path → Notable engineering patterns**.
   - Answer follow-up deep-dives (e.g., auth modes, data secrecy boundaries, dual write paths) by inspecting the actual branching code and adding dedicated appendix notes or a visual diagram ([trust-boundary-diagram.html](./resources/uml-templates/trust-boundary-diagram.html)).
   - **Note pattern (enforced):** open each flow with a plain-language business scenario containing no identifiers; state the business act first in every step and put code references only as trailing lookup anchors (e.g. `(mã: path:line)` in Vietnamese notes). Leading with `CamelCase` names or error-code bullets is the anti-pattern — it forces a reader complaint and a full rewrite.
2. Create an interactive **Sequence Diagram** ([sequence-diagram.html](./resources/uml-templates/sequence-diagram.html)) for the primary backbone stage (and any dense cross-service stage) showing lifelines, return paths, and `alt`/`opt` branches.
3. Persist every explained flow into `docs/learn/stage-<N>-notes.md` and keep the progress table in `docs/learn/README.md` updated.

### Phase 3 — Rebuild / Compile into Documentation Site (`docs/site/`)

When the user asks to publish or compile learnings into a readable web documentation site (such as `docs/site/`):

1. Consult [site-authoring-guide.md](./references/site-authoring-guide.md) for fragment structure, storytelling tone, link rules, and visual QA.
2. Bootstrap from [resources/site-template/](./resources/site-template/):
   - Configure `site.config.json` (`projectTitle`, `repoBlobUrl`, `STARTS`, `NAV`, `LABELS`).
   - Copy the customized UML diagrams from `docs/learn/*.html` into `docs/site/diagrams/`.
   - Author fragments under `docs/site/articles/`:
     - `index.html`: Storytelling hook (concrete relatable scenario) + 3 entry paths + stage summary table.
     - `overview.html` + `uml-*.html`: Overview narrative + embedded `<iframe>` & full-screen links for every UML diagram.
     - `stage-*.html`: Complete stage notes from `docs/learn/` enriched with brief narrative transitions.
     - `reference-map.html`: Ports/processes, storage ownership, domain vocabulary/invariants, and common error codes.
     - `search.html`: Full-text client-side search entry.
3. If GitHub Pages deployment is desired, use [docs-pages.yml.template](./resources/site-template/docs-pages.yml.template) as `.github/workflows/docs-pages.yml`.

### Phase 4 — Verification Before Handing Off

Run these checks after final edits (never report an unrun check):

1. **SVG XML check** on all UML HTML files: extract each `<svg>...</svg>` block and verify well-formed XML via `xml.etree.ElementTree.fromstring`.
2. **Site build & link/anchor validation** (if `docs/site/` was created/updated):
   ```bash
   python docs/site/build.py --output build/docs-site
   ```
   Verify exit status `0`, exact expected page count (no stale files in clean output), zero broken `repo:` file paths, and valid JSON in `build/docs-site/assets/search-data.js`.
3. **Formatting hygiene:** Run `git diff --check` across modified docs and verify markdown formatting conventions (if applicable in the repo).
4. **Deployment check (only if user requested commit/push):** Commit logically grouped changes (following repo commit conventions) and check CI/Pages status rather than assuming deployment succeeded.
