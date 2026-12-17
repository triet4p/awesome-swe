# Documentation Site Authoring & QA Guide

Use this guide when converting `docs/learn/` findings into the static HTML documentation site in `docs/site/` using `resources/site-template/`.

---

## 1. Narrative & Storytelling Rules

Raw code notes answer *"what does line 42 do?"*; a great docs site first makes the reader care **why the system is shaped that way**:

1. **Open `index.html` and `overview.html` with a Concrete Scenario:**
   - Describe one small, real-world input or failure case (e.g., two sentences in one note that carry two different lifecycles; two concurrent edits colliding; a crash mid-import across two datastores).
   - Explain the architecture as the **inevitable answer** to protecting that scenario.
2. **Give Every Stage Page a `.story-box` Hook:**
   - Before diving into headings and code links, connect the stage to the preceding stage in 3–5 sentences.
3. **Preserve 100% Technical Fidelity:**
   - Storytelling introduces the stage; the sections underneath must still carry the full depth of `docs/learn/` (*Why it exists → Execution path → Engineering takeaways*).
   - Keep exact button names, API routes, error codes, config keys, and class/function names verbatim in `<code>...</code>`.

---

## 2. HTML Fragment Contract (`docs/site/build.py`)

Every file in `docs/site/articles/*.html` is an HTML fragment wrapped by `build.py` inside a shared accessible reading shell (sticky header, left sidebar, sticky right TOC, dark/light theme, accent-insensitive client search):

- **Exactly one `<h1>`** per fragment (becomes the `<title>` and sidebar anchor context).
- **Every `<h2>` must have a unique `id`** attribute (`<h2 id="topic">...</h2>`), used for the right-hand *"On this page"* TOC and search section indexing.
- **No duplicate `id` attributes** anywhere inside the same fragment.
- **Zero literal Markdown backticks** inside HTML tags — always use `<code>...</code>`.
- **Internal links:** Use `<a href="other-page.html#anchor">...</a>`; `build.py` validates both page existence and anchor IDs.
- **Source links:** Use `<a href="repo:path/to/file#L10-L25">...</a>`; `build.py` verifies `path/to/file` exists in the repository and rewrites `repo:` to `repoBlobUrl` configured in `site.config.json`.
- **Embedded diagrams:** Put interactive UML HTML files under `docs/site/diagrams/*.html` and embed them via `<iframe class="diagram-frame" src="diagrams/<file>.html" ...>` plus a direct *"Open full screen ↗"* link.

---

## 3. UML Diagram Visual & Technical QA

Before shipping any diagram in `docs/learn/` or `docs/site/diagrams/`:

1. **Self-Contained & Offline:** Zero external CDN fonts, scripts, or CSS; inline `<style>`, `<svg>`, and `<script>`.
2. **Valid SVG XML:** Parse every `<svg>...</svg>` block with `xml.etree.ElementTree.fromstring` — escape `&` as `&amp;` and avoid `<` inside text nodes.
3. **No Text Clipping / Overlaps:**
   - Keep SVG `viewBox` generous enough for labels and legends.
   - Ensure actor/component boxes have padding around multi-line `<tspan>` labels.
   - Route orthogonal or clean connectors without crossing through box text.
4. **Interactive Inspector Panel:** Clicking a Use Case, Component, Lifeline step, or Boundary node updates a dedicated detail panel showing Business Role, Source Files, and Invariants.
5. **Cross-Diagram Navigation:** Top nav links between sibling HTML diagrams use relative filenames (`architecture-diagram.html`, `use-case-diagram.html`, etc.) so they work identically inside `docs/learn/`, inside `docs/site/diagrams/`, and in new tabs.

---

## 4. Pre-Publish Verification Checklist

```bash
# 1. Clean build into temporary output directory (never dirty tracked folders)
python docs/site/build.py --output build/docs-site

# 2. Local browser preview (check desktop ~1440px and mobile ~390px)
python -m http.server 8120 --bind 127.0.0.1 --directory build/docs-site

# 3. Git formatting check
git diff --check
```

Check:
- Search works for both domain terms and exact error codes / class names.
- All embedded diagram iframes load cleanly and open full-screen via their toolbar link.
- If committing and deploying via GitHub Pages, watch the Pages workflow run until completion rather than assuming a push succeeded.
