# skills-omp — versioned local bundle of thirteen skills

An explicit local bundle for `aw-swe skills install --source`, carrying
exactly thirteen skills from the coding-agent-stacks (CAS) tree: the
three pilot skills (reused byte-identically from `../skills-pilot/`,
see its README for their adaptation and provenance) plus ten further
skills bundled verbatim from the same pin, except
`remote-server-execution/SKILL.md`, whose machine-specific endpoint
and project path are replaced as described under Provenance.

| Skill (installed path under `~/.agents/skills/`) | Bundled files |
|---|---|
| `build-databricks-ui` | 10 |
| `codebase-learn-and-docs` | 21 |
| `databricks-slides` | 15 |
| `drawio-architecture-diagram` | 1 |
| `implement-atomic-task` | 2 |
| `log-decision` | 1 |
| `log-lesson` | 1 |
| `log-review` | 1 |
| `manage-plans` | 3 |
| `omp-subagent-flows` | 9 |
| `remote-server-execution` | 1 |
| `scientific-diagram` | 13 |
| `tester` | 1 |

This bundle is **not** part of the binary's embedded default bundle
(the six files a bare `aw-swe skills install` writes) and changes
nothing about it. Installing it writes only the listed payload files
plus the `.aw-swe-skills.json` marker under the skills directory of
the home resolved from `HOME`, then `USERPROFILE`. It writes no
configuration and no role files: roles live in `../roles/` and are a
separate, explicit opt-in copy (see that directory's README). It
never touches a real home unless you point it at one — use an
isolated home for trials.

Non-binding by construction: no skill in this bundle is a gate by
itself. `tester` points only at predicates already bound in the
target repository's committed policy, and `implement-atomic-task`
leaves routing and gate authority with the caller (both reused from
the pilot). The other skills are guidance; a verdict still comes
only from `aw-swe check` over bound predicates.

## Install and status

From a checkout of this repository:

```
aw-swe skills install --source plugins/coding-agent-stacks/skills-omp
aw-swe skills status
```

- Install exits `0` on success and writes the marker last, recording
  the bundle version (`0.1.0`) and the SHA-256 of each installed file.
- Status exits `0` when every marker-listed file matches, `1` on
  drift (it names each edited or missing path), and never writes or
  reinstalls.
- An explicit `--source` never falls back: a missing or invalid
  source exits `2`, installs nothing, writes no marker, and does
  **not** install the embedded default instead.
- Files already in the skills directory that are not in this bundle
  are left untouched and never become managed skills. Status judges
  only the inventory of the last install recorded in the marker.

## References: bundled, external, dropped

Essential references resolve inside the bundle or name their external
source explicitly; the per-file table below is the full accounting.

- **Bundled:** every non-PNG file of the ten added skills —
  `references/`, `scripts/`, text `assets/`, `resources/`
  (site and UML templates), and `archetypes/` — verbatim, plus the
  pilot payloads. Cross-skill links resolve inside this one bundle:
  `manage-plans` links `omp-subagent-flows`'s
  `references/evidence-review-cycle.md` by its `skill://` path, and
  both skills are bundled here.
- **External, named, not bundled:** the caller's `~/.agents/rules/*`
  (named by `omp-subagent-flows` and `manage-plans`; supplied by the
  caller's home, never by this bundle); `log-review`'s review-record
  destination under the caller's `~/.agents/reviews/`; the generated
  `codebase-learn-and-docs` site asset `assets/search-data.js`
  (written by the bundled `resources/site-template/build.py` at site
  build time, not a source file); draw.io Desktop rendering and the
  upstream full draw.io validator/renderer (the pilot draw.io skill
  uses the shared `../drawio/` checker instead — see
  `../skills-pilot/README.md`).
- **Dropped (excluded, named in the table):** all binary PNG example
  and reference images, the upstream `tester/check_repo.py`
  heuristic pre-check, and the upstream draw.io validator script,
  checklist, renderer, and evals — each with its upstream digest
  below, so the exclusion is auditable rather than silent.

## Provenance

Upstream repository: `https://github.com/triet4p/coding-agent-stacks.git`, pinned at commit `b353150759d3599f0fd15052870a4ac7e2a27881`.
Digests below are the SHA-256 of each upstream file at that pin
(recomputed from the pin); a `bundled-verbatim` bundle or role copy
has the same digest, a `reused-pilot` copy is byte-identical to the
`../skills-pilot/` payload for that path, and `bundled-adapted`
differs only as noted. Role copies live in `../roles/` (see its
README for the role table).

**Distribution rights — read before copying this pack anywhere.**
No `LICENSE`/`COPYING` file exists in the upstream tree at the pin,
so distribution rests on owner decisions, not a license file. The
repository owner's decision of 2026-12-16 permits distributing only
the pilot payloads listed in `../skills-pilot/README.md` — the three
`reused-pilot` files above (and the verbatim summary template) are
covered by it. **Every other payload in this pack is not covered by
that decision: its distribution status is unconfirmed pending a
separate owner decision.** Until that decision exists, treat this
pack as local worktree/evidence material, not as an approved
distribution.

Kept, changed, dropped — in one line each: the ten added skills are
kept verbatim (references, scripts, templates, archetypes included);
`remote-server-execution` is changed only to drop its machine
endpoint/project path for a caller-named target and to state that
connection, push, and remote execution require the caller's explicit
authorization; binary images, the heuristic tester script, and the
upstream draw.io validator/renderer/evals are dropped (named above).

### Bundled skill files

| Upstream path (at the pin) | SHA-256 | Bundle path | Disposition |
|---|---|---|---|
| `.agents/skills/build-databricks-ui/SKILL.md` | `4aaee27ddd38c282a3657c27e540ca2bb038d4e6cdde05c0a9627177d434f643` | `skills-omp/build-databricks-ui/SKILL.md` | bundled-verbatim |
| `.agents/skills/build-databricks-ui/agents/openai.yaml` | `89c18b0c7036259add14e9354067f475bd472c2470396d0420a429b7fb56285d` | `skills-omp/build-databricks-ui/agents/openai.yaml` | bundled-verbatim |
| `.agents/skills/build-databricks-ui/assets/react-shell.tsx` | `0d23815173a90feb7e01b6a14940f6883c8b5365f7215da62a82ae209a56be49` | `skills-omp/build-databricks-ui/assets/react-shell.tsx` | bundled-verbatim |
| `.agents/skills/build-databricks-ui/assets/reference-board-dark.svg` | `7c91d3b2334cb818a93decaff737b7530c1a987cac4b00a45060d3b43e8c2bca` | `skills-omp/build-databricks-ui/assets/reference-board-dark.svg` | bundled-verbatim |
| `.agents/skills/build-databricks-ui/assets/reference-board-light.svg` | `efa21c4b576253426b7ce4512742e2348ab73c9a06fa5a66a3172a281b9a8c5c` | `skills-omp/build-databricks-ui/assets/reference-board-light.svg` | bundled-verbatim |
| `.agents/skills/build-databricks-ui/assets/workspace-theme.css` | `ea2f5869297593da1aa504d64b2ad054ff9ecec1bd2b93147001f4194889aa33` | `skills-omp/build-databricks-ui/assets/workspace-theme.css` | bundled-verbatim |
| `.agents/skills/build-databricks-ui/references/design-language.md` | `ea93b7593acbb2996d76c8a89d542ea59efdb6950592617c6271e249640e4e4b` | `skills-omp/build-databricks-ui/references/design-language.md` | bundled-verbatim |
| `.agents/skills/build-databricks-ui/references/page-patterns.md` | `1aec73961f5aa1778359c22f43719693c207b34ee72e75c6ea206d7484ab9f15` | `skills-omp/build-databricks-ui/references/page-patterns.md` | bundled-verbatim |
| `.agents/skills/build-databricks-ui/references/visual-audit.md` | `f02fa7b49db14c68f07b2f15041b7f68f77145d0998443513d599ba18fcc3f05` | `skills-omp/build-databricks-ui/references/visual-audit.md` | bundled-verbatim |
| `.agents/skills/build-databricks-ui/scripts/check-ui-contract.mjs` | `7623788fff46b25c0f58a4bf54adc7cf39f4c307238049b5fe10bfe093c752fa` | `skills-omp/build-databricks-ui/scripts/check-ui-contract.mjs` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/SKILL.md` | `283b8ac5acf088783c17bf1c4a6c86f0c766ac1de933834b12a20d968aecb470` | `skills-omp/codebase-learn-and-docs/SKILL.md` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/references/learning-templates.md` | `4def734532701077dd02cb0254daa2f67dcf47e8b7738e6eaa4c760279af9d25` | `skills-omp/codebase-learn-and-docs/references/learning-templates.md` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/references/site-authoring-guide.md` | `bcdc4220653b5656457c333fef2420a8ba6e6721e9df8df55798f165bc0cf150` | `skills-omp/codebase-learn-and-docs/references/site-authoring-guide.md` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/.nojekyll` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` | `skills-omp/codebase-learn-and-docs/resources/site-template/.nojekyll` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/articles/index.html` | `7874171ec7f38a4b9f36369661412dec4102e7662af625944334439b68dda71f` | `skills-omp/codebase-learn-and-docs/resources/site-template/articles/index.html` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/articles/overview.html` | `0ebdabc8429a53165633522ff57a4e69d8744e67c26aeb20b51d8c333288d61f` | `skills-omp/codebase-learn-and-docs/resources/site-template/articles/overview.html` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/articles/reference.html` | `dc13f1cb3fe59347506826a0208a81900f454905ac275eae274208bb7ea50a4e` | `skills-omp/codebase-learn-and-docs/resources/site-template/articles/reference.html` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/articles/search.html` | `3ae398d0889765982be9465a038f81e6f8a54ea347cab43773630eaf6ee64bfa` | `skills-omp/codebase-learn-and-docs/resources/site-template/articles/search.html` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/articles/stage-1.html` | `229f19a357d866e293f834a38355ae585153980a69b4a15eb94c9c57a59fe2d6` | `skills-omp/codebase-learn-and-docs/resources/site-template/articles/stage-1.html` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/articles/uml-page.html` | `083739459a7cf4d2c052e4879726f016331ed544cb09b7c775fb66e1595f755f` | `skills-omp/codebase-learn-and-docs/resources/site-template/articles/uml-page.html` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/assets/reading.css` | `20450bcd305deafc97b6008e8c0b56f8f70cb7816dfb282ef87081d2dfb949a5` | `skills-omp/codebase-learn-and-docs/resources/site-template/assets/reading.css` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/assets/search.js` | `7ec474e384e018c932cecee70be0b96ca168f747884046688990180fbf3b2b3d` | `skills-omp/codebase-learn-and-docs/resources/site-template/assets/search.js` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/assets/toc.js` | `6d58d3424654bc9012e07b394ed904d1e96eb2cf2929673514afa6ac8b529dea` | `skills-omp/codebase-learn-and-docs/resources/site-template/assets/toc.js` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/build.py` | `46fe0188180eb706680e984d5f595cf5bfb14b2ae584d4044fe4b76fcf8e493b` | `skills-omp/codebase-learn-and-docs/resources/site-template/build.py` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/docs-pages.yml.template` | `d10cb27c97a9f6d4c0a96a111bc569fb9b3c23f69f07ec56b839bbc390d51e0c` | `skills-omp/codebase-learn-and-docs/resources/site-template/docs-pages.yml.template` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/favicon.svg` | `2473e647628e3ef071724b67cde0bbb925cf5024390f632b4224654752dbdcc5` | `skills-omp/codebase-learn-and-docs/resources/site-template/favicon.svg` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/site-template/site.config.json` | `9d1ef8742d9342dbe8cb62d0656aefaac08e192a50e8d01fb59b4f0ee1c7131f` | `skills-omp/codebase-learn-and-docs/resources/site-template/site.config.json` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/uml-templates/component-diagram.html` | `17caaeb9e2d64fde3527888fe64dc11789b52a2c1d8bc572b59c0153065105f2` | `skills-omp/codebase-learn-and-docs/resources/uml-templates/component-diagram.html` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/uml-templates/sequence-diagram.html` | `c38aee6b985280ec910f1c5c59b78cff580d14fc682a9001177ac89d9a8443a1` | `skills-omp/codebase-learn-and-docs/resources/uml-templates/sequence-diagram.html` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/uml-templates/trust-boundary-diagram.html` | `b4579d2b3de57d2fb310cf471f5bbbb46159a5a48034d713fb9a4003b369dd6c` | `skills-omp/codebase-learn-and-docs/resources/uml-templates/trust-boundary-diagram.html` | bundled-verbatim |
| `.agents/skills/codebase-learn-and-docs/resources/uml-templates/use-case-diagram.html` | `5abd87b65ee8c5d464867d389ef3be306733a6caafb8b3a5a02d5fe5828e9a6d` | `skills-omp/codebase-learn-and-docs/resources/uml-templates/use-case-diagram.html` | bundled-verbatim |
| `.agents/skills/databricks-slides/SKILL.md` | `3b91a507447ccb067c39ebd5df3c19efa0d69959f2edb9f5bc5eeb0be71d53be` | `skills-omp/databricks-slides/SKILL.md` | bundled-verbatim |
| `.agents/skills/databricks-slides/agents/openai.yaml` | `43ec77123c9936a832f7f6f89fd25afd3284d94b9b1b428f15be6e4db38881c0` | `skills-omp/databricks-slides/agents/openai.yaml` | bundled-verbatim |
| `.agents/skills/databricks-slides/assets/README.md` | `46e4f80af30c2f0f280a9f0d9a72a60be56c2d3233b9ed4f73396398d9b609b6` | `skills-omp/databricks-slides/assets/README.md` | bundled-verbatim |
| `.agents/skills/databricks-slides/assets/deckkit_starter.py` | `b7e0f4f5b67345e5b83a4cf4207c8ee4f14fee2ef04e08931b4bd935d49e504d` | `skills-omp/databricks-slides/assets/deckkit_starter.py` | bundled-verbatim |
| `.agents/skills/databricks-slides/assets/tokens.json` | `01a9344ab39a02bef5b00945ddb5d2a455a1220bfa47437b0874c92e87809b34` | `skills-omp/databricks-slides/assets/tokens.json` | bundled-verbatim |
| `.agents/skills/databricks-slides/references/image-evidence.md` | `b105c1c77466ee856dd76438480278c7aaa43dc0be3cc655629c99127f4dc596` | `skills-omp/databricks-slides/references/image-evidence.md` | bundled-verbatim |
| `.agents/skills/databricks-slides/references/layout-spec.md` | `89a2e273f064e688b42776b38a719a39b08e887d36a61f40540f257d84353257` | `skills-omp/databricks-slides/references/layout-spec.md` | bundled-verbatim |
| `.agents/skills/databricks-slides/references/localization.md` | `4aa63d76fcbe3ebadc7b85837350aa42a525f533c0cc6743c82aae55fc28f6fd` | `skills-omp/databricks-slides/references/localization.md` | bundled-verbatim |
| `.agents/skills/databricks-slides/references/powerpoint-workflow.md` | `c3f1790572c85958ee1b439a79ba10dde20d79ed91c20d030a478bfed2377305` | `skills-omp/databricks-slides/references/powerpoint-workflow.md` | bundled-verbatim |
| `.agents/skills/databricks-slides/references/qa-gates.md` | `a5dd7e41ae1ef56d9ce09422d2b279d230712b59e9d0f406dbdcdfe936bbc041` | `skills-omp/databricks-slides/references/qa-gates.md` | bundled-verbatim |
| `.agents/skills/databricks-slides/references/repetition-rules.md` | `297f0962b5a5e854e66205459e00f72a172994116930588e0cb81033cb0c35a9` | `skills-omp/databricks-slides/references/repetition-rules.md` | bundled-verbatim |
| `.agents/skills/databricks-slides/references/topology-catalog.md` | `8c67d0c3af8598153e242d0d22fa343370f614c5fbabf954b6ffcc2d000ae3d0` | `skills-omp/databricks-slides/references/topology-catalog.md` | bundled-verbatim |
| `.agents/skills/databricks-slides/scripts/check_deck.py` | `b9627ed5418acb6c4dac5bba85c434c30ef7937f806db01b715a797823757ca7` | `skills-omp/databricks-slides/scripts/check_deck.py` | bundled-verbatim |
| `.agents/skills/databricks-slides/scripts/check_layout_budget.py` | `f266732a3d54b15427254b48c92c8f5f13a540df1227cc040a63873cb368622a` | `skills-omp/databricks-slides/scripts/check_layout_budget.py` | bundled-verbatim |
| `.agents/skills/databricks-slides/scripts/render_slides.py` | `722cb89d8d1d7dbb29213f9e1ca4aec2c870c65206e5dafd3a86d42886dbab2a` | `skills-omp/databricks-slides/scripts/render_slides.py` | bundled-verbatim |
| `.agents/skills/drawio-architecture-diagram/SKILL.md` | `c4e507dd78c719b7291a8698edc4128f9f97cc7c13491c8615f60c0ac09b5f4c` | `skills-omp/drawio-architecture-diagram/SKILL.md` | reused-pilot — byte-identical reuse of the skills-pilot payload (owner-approved 2026-12-16) |
| `.agents/skills/implement-atomic-task/SKILL.md` | `5bf94f302dc0a765003b42a979b4a2763ce099a2c79ae68d525cdc2a74b9db8c` | `skills-omp/implement-atomic-task/SKILL.md` | reused-pilot — byte-identical reuse of the skills-pilot payload (owner-approved 2026-12-16) |
| `.agents/skills/implement-atomic-task/references/_ARTIFACT_SUMMARY_TEMPLATE.md` | `bbfc99cfebb7b5df3a5e4d7fb54b00066dfeb06b60e37fff645a86e936ec2caa` | `skills-omp/implement-atomic-task/references/_ARTIFACT_SUMMARY_TEMPLATE.md` | bundled-verbatim |
| `.agents/skills/log-decision/SKILL.md` | `65d3aab71ed6f032c53ac9451526942c9aaf00b021163ed05964179120ebf400` | `skills-omp/log-decision/SKILL.md` | bundled-verbatim |
| `.agents/skills/log-lesson/SKILL.md` | `d40cad79dbc54403038b85302a38e90a4a4d89203029e76da42d37cbe105a864` | `skills-omp/log-lesson/SKILL.md` | bundled-verbatim |
| `.agents/skills/log-review/SKILL.md` | `e08667d64cb47483a0632b85a8f329bd1bc0632a91a375c5a84d912b9be513f4` | `skills-omp/log-review/SKILL.md` | bundled-verbatim |
| `.agents/skills/manage-plans/SKILL.md` | `4419eb600542614ec9a2dc2e41289e9797e2d2ef5a681ded8dc7190fb8f181c0` | `skills-omp/manage-plans/SKILL.md` | bundled-verbatim |
| `.agents/skills/manage-plans/references/_GLOBAL_PLAN_TEMPLATE.md` | `3ba76d36ef11015c821b3e2204d0b12f2663122d6c10052d505cbe5a4975df97` | `skills-omp/manage-plans/references/_GLOBAL_PLAN_TEMPLATE.md` | bundled-verbatim |
| `.agents/skills/manage-plans/references/_SPRINT_PLAN_TEMPLATE.md` | `eba4cb3c3b4569cd090c575d634df98d0cc59c6eb4d8e8b520e54e0633dd0c08` | `skills-omp/manage-plans/references/_SPRINT_PLAN_TEMPLATE.md` | bundled-verbatim |
| `.agents/skills/omp-subagent-flows/SKILL.md` | `5cd3a8245d155e5dd561320e0bd77fbedd03c95177858280e856bbd7b8c17495` | `skills-omp/omp-subagent-flows/SKILL.md` | bundled-verbatim |
| `.agents/skills/omp-subagent-flows/references/advisor.md` | `0e2d1112c5ee405b18bb78c4d93f440cd86e5d04c92e7e3d80d5ad43bc96d453` | `skills-omp/omp-subagent-flows/references/advisor.md` | bundled-verbatim |
| `.agents/skills/omp-subagent-flows/references/change-history.md` | `e7e87ed25d00e7cecddbd2ed714286fe0d3109004c200c9dccec4fd9b905db98` | `skills-omp/omp-subagent-flows/references/change-history.md` | bundled-verbatim |
| `.agents/skills/omp-subagent-flows/references/checkpoint-git-safety.md` | `e9a87443b1f20fa076bad2485bd54c0b1ab54b81c8784a46464348b389739a10` | `skills-omp/omp-subagent-flows/references/checkpoint-git-safety.md` | bundled-verbatim |
| `.agents/skills/omp-subagent-flows/references/evidence-review-cycle.md` | `6a7a526d282e1be4ee356062684b75dbb2ab78686f2512f314053327dbe86603` | `skills-omp/omp-subagent-flows/references/evidence-review-cycle.md` | bundled-verbatim |
| `.agents/skills/omp-subagent-flows/references/operator.md` | `8ad8a9e3d19e728e8bfdb636161266725e9d38338d989b08aafc6d57a9545a1e` | `skills-omp/omp-subagent-flows/references/operator.md` | bundled-verbatim |
| `.agents/skills/omp-subagent-flows/references/orchestration-and-roles.md` | `fd92d8a2acda09c4b97134be5c177d0297864f33e104d5d3ebddf07945320c60` | `skills-omp/omp-subagent-flows/references/orchestration-and-roles.md` | bundled-verbatim |
| `.agents/skills/omp-subagent-flows/references/progress-supervision.md` | `ffdff67ca278d89d7ebcab353c083ffde1b7540130f38cd0d558cb6950b1b43d` | `skills-omp/omp-subagent-flows/references/progress-supervision.md` | bundled-verbatim |
| `.agents/skills/omp-subagent-flows/references/replacement-and-handoff.md` | `930247762a481ccdf97cb089e26f5c9d60f965eb363d2c714f225897d801d5f6` | `skills-omp/omp-subagent-flows/references/replacement-and-handoff.md` | bundled-verbatim |
| `.agents/skills/remote-server-execution/SKILL.md` | `109961be742ae94df7481fc033be1e31c3b8ac6bf90a732d43549e8f5045b551` | `skills-omp/remote-server-execution/SKILL.md` | bundled-adapted — machine endpoint and project path replaced by caller-named target; authority sentence added (connection/push/remote execution only when the caller authorizes) |
| `.agents/skills/scientific-diagram/DESIGN.md` | `644cb4ca178792216ec0e3e80c0dbcbc79773cb3ed956ff9a9ffba0c561d4983` | `skills-omp/scientific-diagram/DESIGN.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/README.md` | `de622d184bf26a467adc1f5f34f47eceea2f9917fd8ec00ed7d83598a71173ba` | `skills-omp/scientific-diagram/README.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/SKILL.md` | `eab26ba0d8d5e5908b669b68ec5a3494187e74a88c590d510253d2ce7fd130be` | `skills-omp/scientific-diagram/SKILL.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/archetypes/architecture-map.md` | `4e97be95597a88cc22aa60cc3cc412854d7cb109982f90647ff00f391e0ecc45` | `skills-omp/scientific-diagram/archetypes/architecture-map.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/archetypes/authority-stack.md` | `face6b24cf98adf9a5b94699492ed2fec7622771f4f8c2c400a0d3a519ee740b` | `skills-omp/scientific-diagram/archetypes/authority-stack.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/archetypes/escalation-ladder.md` | `912ba67869ee209f30744c413a67411a4ce3ef80464e726cebe5eb8dcb9434d1` | `skills-omp/scientific-diagram/archetypes/escalation-ladder.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/archetypes/evaluation-matrix.md` | `36fa901ddc2923dc5830960f7d0535a2512efd34a797538edb0cf3dd94b0ef05` | `skills-omp/scientific-diagram/archetypes/evaluation-matrix.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/archetypes/failure-recovery-graph.md` | `7f97a12c0934c6ea8fc50fef54bdd651bdb3635a2ded26416776aa7e58a3f876` | `skills-omp/scientific-diagram/archetypes/failure-recovery-graph.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/archetypes/flywheel.md` | `1a59b049aa4c2bd0616d52d5d6adbf4e9466dbd60a314ce965193595b705a8a4` | `skills-omp/scientific-diagram/archetypes/flywheel.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/archetypes/frontier-curve.md` | `81a3e22d9c1471e7ae51818f0c33235b1ab7cc7875bc0c68f2ad80c0354f3319` | `skills-omp/scientific-diagram/archetypes/frontier-curve.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/archetypes/routing-graph.md` | `b3c2e86db968c6950f7b135582bd3b121d4dcd44b8e8ffb419a37c0abffabbb1` | `skills-omp/scientific-diagram/archetypes/routing-graph.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/archetypes/strategic-map.md` | `c014552bfb2680bd775525a394ce313bdb7c3665d5a05d9436b2de796f0ebfcd` | `skills-omp/scientific-diagram/archetypes/strategic-map.md` | bundled-verbatim |
| `.agents/skills/scientific-diagram/examples/README.md` | `910888444b557619dea5037010ebd3f0ac3eadd53fb919ed0e2ca344bd3f8a05` | `skills-omp/scientific-diagram/examples/README.md` | bundled-verbatim |
| `.agents/skills/tester/SKILL.md` | `fc72634ad6e17a7f40db3cd6b7cd178c8f3d51959c11776bcac90e096ce31fdf` | `skills-omp/tester/SKILL.md` | reused-pilot — byte-identical reuse of the skills-pilot payload (owner-approved 2026-12-16) |

### Excluded files (named, with upstream digest)

| Upstream path (at the pin) | SHA-256 | Bundle path | Disposition |
|---|---|---|---|
| `.agents/skills/databricks-slides/assets/example-code.png` | `50eae057ffa5393203a5965cc4dfaf273d31fdd388c054902cb18066523405ad` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/example-concept-decision.png` | `7bb4396dd79a04cae2ba4e414ab7d6dcb07217e3be74f0705592452e78d28b8c` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/example-cover.png` | `dfe883de770acd0c2aa79db2e75c8510fa359a27060fa72db2efc5eef22b6be6` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/example-divider.png` | `4d1b1f273cd1ac6dd3b3a333e931f9ba985d4057d562e3b37adeec1611f60ec4` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/example-myth-rows.png` | `9459539f540fbe783e1bbed430d7cdd66db45470bcec59d68f61b2c0701076b7` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/example-roadmap.png` | `05424d02ad05955db71661aa0fe574b0871187e82a80a19045037f714f7d0c69` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/example-summary.png` | `fbe83822eb45da5a8dcf862fd7d3d1d709ea9692f17145cedfb747b884426c13` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/example-topology-containment.png` | `11bf1d64b593c27a761210d7c2bd1514876575de1804a22c4c7c67c3594f9b2f` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/example-topology-medallion.png` | `a139bba042936830da9d415966d8b72e428da8845650594b656253c761245eef` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/example-topology-pyramid.png` | `8c6683c071e986d47394ca255018c73e454f5df0d9e89dcfc974c8918aa68e3b` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/example-topology-quadrant.png` | `a91dc43550a2f3ecada0783ae3fa5381807df5f0921c26cff738146a4c3ff3aa` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/example-ui-evidence.png` | `fcde7015ff62e92343d6c0515a2d51110845430c164e10e92e37acd4761fd36c` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/textonly.png` | `c607322f320cf10c0777b7215fb922f4de0fbb54dd508734723e04824658be80` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/textwithimage.png` | `7ccf1065c7fd3a0ae43745bc19d62a946b3590568ba7fd888a36c17abbd619ff` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/title.png` | `6342bcac17255f5ae2dacfaf850f29cf3746c0d5b0efd5a57d9cb7e604c1a6e6` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/databricks-slides/assets/withimage.png` | `c4d57904c55d86d3ac4f77d1d5f17d3054c5daaea57928e82b98723b189b562b` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/drawio-architecture-diagram/evals/evals.json` | `2c065b8d3668292fb8c0bca26808636895abefec073fa6e8cf6202392cf16bd2` | — | excluded-external — not bundled by the pilot bundle either; see ../skills-pilot/README.md provenance dispositions |
| `.agents/skills/drawio-architecture-diagram/references/CTC.png` | `53bd0f103000d4f5e554aa707b0108c6fd4f5c62aaf0b20260dc5a7d975993eb` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/drawio-architecture-diagram/references/visual-quality-checklist.md` | `ab46eafc83eac4ea440b3f2faa78ccd8b577bad96417ce86bfb22c680bf2eed6` | — | excluded-external — not bundled by the pilot bundle either; see ../skills-pilot/README.md provenance dispositions |
| `.agents/skills/drawio-architecture-diagram/references/vla2.png` | `83c072a1c427a94f1bd56d9b90b67b5b55f814b859a6bcd9554ca41b866583c4` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/drawio-architecture-diagram/scripts/render_drawio.ps1` | `be4b59c8d0d8bc7342957d8d19bed17d668fe3b172a5e048714b6ad87093556d` | — | excluded-external — not bundled by the pilot bundle either; see ../skills-pilot/README.md provenance dispositions |
| `.agents/skills/drawio-architecture-diagram/scripts/validate_drawio.py` | `1cb41a7b94a42997a4920b8e5902cdf03719a91bb60eb795c1d3a40dc00f4f93` | — | excluded-external — not bundled by the pilot bundle either; see ../skills-pilot/README.md provenance dispositions |
| `.agents/skills/scientific-diagram/examples/authority_timescale_stack.png` | `4ca1024e3af934fba717a697ccc88fde2a6cbe7ac4615890896012952ab5821b` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/scientific-diagram/examples/data-economy.png` | `708c82310a74f96f841870a98b9e5b28742f49c1552c5182c6b9140a21bf4db4` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/scientific-diagram/examples/evaluation-matrix.png` | `0a4d89cfebc3e149c21fd5e53960c6133282883357cd91e48a50e8d4c7319ee9` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/scientific-diagram/examples/failure-recovery-learning.png` | `dc3d203b403734b71c1107590b032b958fe6d6ac3a14873cfdd1efd79e4f2ba3` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/scientific-diagram/examples/improvement-ladder.png` | `2fbefcd6ec382b40d9eff0709d859284209796ff8088cb7d51f7c38b733f289c` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/scientific-diagram/examples/research-option-map.png` | `932ec1df589301160f157e188e39c845cfa470d2cd25e9e75592e6474eba79d9` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/scientific-diagram/examples/specialist-first-routing.png` | `6a0e7f0239102967752c93806bbc30b56d1b573f995f281b1ff3e524e9314dd1` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/scientific-diagram/examples/unified-architecture.png` | `0740a242d48f1d95d9cf2f70f7f0a8af56e8537195719f0c6d7f51ce4659bb35` | — | excluded-external — binary example/reference image; not imported, source is the pinned upstream path below |
| `.agents/skills/tester/check_repo.py` | `437efaa3c80ba9c2ba5effb2eb8ccb1a98a46c4fa566ae617eb94fbef727dba9` | — | excluded-external — not bundled by the pilot bundle either; see ../skills-pilot/README.md provenance dispositions |
