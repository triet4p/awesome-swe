# Adaptive Learning & Discovery Templates

Never force every repository into the same stage list. Inspect the codebase in **Phase 0**, identify its **primary complexity axes**, and select or remix one of the starter templates below to create `docs/learn/README.md`.

---

## 1. Choosing the Right Learning Lens (Quick Matrix)

| If the codebase is primarily... | Start reading from... | Suggested Stage Archetype | Key UML Diagrams to Prioritize |
|---|---|---|---|
| **Stateful Full-Stack / SaaS / Desktop App** | Auth/Context middleware → Core write flow → Persistence | **Template A** (Core Slice → Authoring/AI → Read/Query → Sync/Ops → Packaging) | Use Case + Component + Sequence (Core) + Trust Boundary |
| **Backend Microservice / Event Pipeline** | Ingress/API contract → State machine / Event handler → Storage/Outbox | **Template B** (Ingress → Core Domain → Async/Projection → Resilience → Infra) | Component + Sequence (Command & Event) |
| **Library / SDK / CLI / Compiler** | Public API surface → Internal IR / Pipeline → Extension hooks | **Template C** (Public Surface → Execution Kernel → Plugins/Adapters → Errors/Compat → Build/Release) | Component (Module Layers) + Sequence (Pipeline) |
| **Data / ML / Agent Workflow** | Schema/Input contracts → Orchestrator/Trainer → Guardrails/Eval | **Template D** (Ingestion → Processing/Model → Eval/Safety → Serving → Infra) | Component (Pipeline Topology) + Sequence (Run Lifecycle) |

---

## 2. Archetype Stage Templates (Mix & Match Freely)

### Template A — Stateful Full-Stack / Local-First Application

1. **Stage 1 (Backbone Vertical Slice):** Workspace/Tenant/Project selection → Primary deterministic capture/write flow → Validation/Review → Commit/Receipt separation.
2. **Stage 2 (Assisted Authoring / Configuration / AI):** Draft editing with optimistic locks → Provider config & secret encryption → Bounded AI proposals & human-in-the-loop gates.
3. **Stage 3 (Read Models, Search & Derived Views):** Graph/list projections (hiding internal IDs) → Grounded search/Q&A → Stale/partial detection & rule rebuilds.
4. **Stage 4 (External Integrations & Multi-Store Maintenance):** Read-only/push connectors & cursor safety → Export/Import archives under write fences → Multi-store deletion & recovery journals.
5. **Stage 5 (Host Shell, Packaging & Operations):** Desktop/container entrypoint → Child-process supervision & kill-on-close safety → Backup/restore & diagnostics.

### Template B — Distributed Backend / Event-Driven Service

1. **Stage 1 (API Gateway & Command Intake):** Request authentication, rate limits, idempotency keys, schema validation.
2. **Stage 2 (Domain Aggregate & Transaction Boundary):** Core invariants, DB locking/concurrency control, outbox/event emission.
3. **Stage 3 (Async Consumers & Read Projections):** Worker loops, consumer offsets, eventual consistency & stale read handling.
4. **Stage 4 (Failure Handling & Data Migration):** Retries, circuit breakers, dead-letter queues (DLQ), backfill/replay tooling.
5. **Stage 5 (Telemetry, Readiness & Deployment):** Health/readiness probes, structured logs/metrics, graceful shutdown.

### Template C — Library / SDK / CLI Tool

1. **Stage 1 (Ergonomic Entry & Public Contract):** CLI flags / public classes / type exports, input validation, defaults.
2. **Stage 2 (Core Kernel / Transformation Pipeline):** Parsing, IR/AST representation, pure transformation steps, invariants.
3. **Stage 3 (Extensibility & Adapters):** Plugin/provider interfaces, discovery registry, lifecycle hooks.
4. **Stage 4 (Error Taxonomy, Edge Cases & Compatibility):** Typed errors, serialization/encoding edge cases, backwards-compat shims.
5. **Stage 5 (Packaging, Testing Harness & Distribution):** Build scripts, fixtures/golden tests, binary bundling or wheel/npm publishing.

### Template D — Data / ML / AI Pipeline

1. **Stage 1 (Contracts & Data/Prompt Ingestion):** Input validation, canonicalization, lineage/version hashing, PII/secret redaction.
2. **Stage 2 (Core Computation / Inference Orchestration):** Batching, prompt/schema builders, provider adapters, deterministic post-processing.
3. **Stage 3 (Verification, Evaluation & Guardrails):** Citation/grounding gates, abstention rules, benchmark harnesses.
4. **Stage 4 (Artifacts, Caching & Registry):** Content-addressed stores, replay caches, model/dataset versioning.
5. **Stage 5 (Scheduling, Cost Budgets & Runtime Ops):** Quotas, timeouts, fallback behavior, reproducible environments.

---

## 3. Standard Note Structure per Flow (`docs/learn/stage-<N>-notes.md`)

Keep every flow walkthrough structured consistently so readers never get lost in code dumps:

```markdown
## <Flow ID / Name> — <Short Business Goal>

**Entrypoints:** `<UI screen or CLI>` → `<API / handler>` → `<Core / Storage>`

### 1. Why Does This Flow Exist? (Business Context)
- What user problem or failure mode happens if we skip this layer?
- How does this flow differ from adjacent/similar flows in the repo?

### 2. Execution Path Through the Code
1. **Boundary / Input (`<file#line>`):** Validation, normalization, idempotency or concurrency guards.
2. **Orchestration (`<file#line>`):** Context/auth injection, cross-store coordination, fail-closed checks.
3. **Core / Persistence (`<file#line>`):** Atomic write, schema/invariant enforcement, what is written where.

### 3. Noteworthy Engineering Patterns (Skip Mundane Boilerplate)
- Highlight only 2–4 genuinely transferable insights (e.g., optimistic locking, atomicity tricks, secret isolation, encoding/coordinate normalization).
```

---

## 4. `docs/learn/README.md` Skeleton

```markdown
# <Project Name> — Codebase Learning Map

## Foundational Maps
- [UML Use Case Diagram](use-case-diagram.html) — Actors, capabilities, responsibility boundaries.
- [UML Component Diagram](architecture-diagram.html) — Actual runtime processes, protocols, datastores, non-active placeholders.
- [Core Sequence Diagram](core-sequence-diagram.html) — End-to-end call cadence across lifelines.
- [Trust & Data Boundary](trust-boundary-diagram.html) — Auth modes & server-only vs client-allowed data (if applicable).

## Reading Principles
1. Start with the two static UML maps before diving into individual files.
2. Trace vertical slices from core deterministic paths outward to integrations and ops.
3. Prioritize business intent and write-ownership boundaries before syntactic details.

## Stage Roadmap

| Stage | Scope / Flows | Core Questions to Answer | Detailed Notes | Status |
|---|---|---|---|---|
| **Stage 1 (Start)** | `<Flow 1 → Flow 2>` | `<Key invariants / domain splits>` | [stage-1-notes.md](stage-1-notes.md) | `[~]` In progress |
| **Stage 2** | `<Flow 3 → Flow 4>` | `<Key invariants>` | [stage-2-notes.md](stage-2-notes.md) | `[ ]` Pending |
```
