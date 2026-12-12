# Data Model: Packages Constitution Refactor

**Feature**: 012-packages-constitution-refactor
**Date**: 2026-12-12

This feature introduces no new runtime data. The entities below are the spec's Key Entities made precise for implementation: they describe the package's contract structure that the refactor must establish and preserve. No entity is persisted; models remain plain serializable records (Core Principle II).

## Entities

### Canonical Contract

A schema-defined data shape that is the single authoritative source for one concept.

| Field | Description |
|---|---|
| `name` | Contract name (e.g. `LLMRequest`, `Message`, `StreamEvent`, `AIError`, `Usage`, `MediaAsset`) |
| `canonicalSource` | File owning the definition — a schema in `packages/ai/src/core/*.ts` for schema-first contracts |
| `derivedType` | The TypeScript type derived from the schema (`Schema.Schema.Type<typeof X>`); hand-written mirror only where FR-008 permits |
| `exposedSurfaces` | Which declared entry points expose it (`@openagent/ai`, `@openagent/ai/effect`, `@openagent/ai/apis`, `@openagent/ai/providers`, `@openagent/ai/testing`) |
| `mirrorOf` | Optional: the canonical contract it mirrors across surfaces, when a deliberate mirror is retained per R-01 |
| `driftTest` | Required when `mirrorOf` is set: compile-time equality/boundary test path (`packages/ai/test/types/`) |

**Rules**

- Exactly one `canonicalSource` per contract name; the audit baseline found 39 names defined in both `public-types.ts` and `core/*.ts` — slice 2 (research R-01) eliminates or drift-tests each.
- Schema-first contracts (request, message, media asset, stream event, structured error, usage) are defined by their schema; consumers derive types, never redefine them.
- Identity: the contract `name` plus its canonical source file. Two definitions of one name in different files without a `mirrorOf` link is a defect (SC-001 audit).

**Relationships**

- A Public Surface *exposes* zero or more Canonical Contracts.
- A Module *owns* one or more Canonical Contracts.

### Public Surface

A declared entry point consumers may import.

| Field | Description |
|---|---|
| `specifier` | Export-map specifier (`@openagent/ai`, `@openagent/ai/effect`, `@openagent/ai/internal`, `@openagent/ai/testing`, `@openagent/ai/apis`, `@openagent/ai/providers`) |
| `entryFile` | `packages/ai/src/index.ts`, `effect.ts`, `internal.ts`, `testing.ts`, `apis.ts`, `providers.ts` |
| `stability` | `stable` or `advanced-unstable` (per `docs/architecture/contracts.json`) |
| `consumers` | Declared consumers (sidecar, package-internal, tests) |
| `leakGuarantee` | What must never cross: root surface carries zero Effect types; `/internal` is never imported by `apps/sidecar`; desktop imports no surface at all |

**Rules**

- Consumers import only declared specifiers — never deep source paths (Core VIII information hiding).
- Stability changes or entry removal require an FR-006 justification (Core II/III/VIII necessity); research R-02 retains all six current entries.

**Relationships**

- A Public Surface is *backed by* one or more Modules.
- The sidecar *consumes* `@openagent/ai`, `@openagent/ai/providers`, `@openagent/ai/testing` (tests), and declares `@openagent/ai/effect` + `@openagent/ai/apis` as stable surfaces.

### Module

A responsibility-owned unit under `packages/ai/src/`.

| Field | Description |
|---|---|
| `path` | Module area (`core/`, `runtime/`, `registry/`, `providers/`, `apis/`, top-level entry files) |
| `responsibility` | One-sentence owned concern |
| `owner` | Accountable maintainer role (recorded in architecture docs when changed) |
| `publicEntry` | The declared specifier through which it is reachable |
| `nonResponsibilities` | What it explicitly does not own |
| `allowedDependencies` | Modules/contracts it may import; direction points toward stable contracts only, no cycles |

**Rules**

- Deleting or splitting a module requires a clarified responsibility boundary (Core VIII) — relocation alone is not modularization.
- Domain modules (`core/`, `registry/`, pure protocol lowering in `apis/`) must not import UI, DOM, or platform bindings (Core II UI-agnostic rule).

**Relationships**

- A Module *owns* Canonical Contracts and *backs* Public Surfaces.
- The Advanced Concept Inventory *references* Modules where concepts live.

### Advanced Concept Inventory

The enumerated audit artifact driving slice work (spec SC-003).

| Field | Description |
|---|---|
| `concept` | The advanced technique (e.g. a wrapper, a defensive re-parse, a duplicated type mirror) |
| `location` | File(s) under `packages/ai/src/` where it appears |
| `justification` | Constitution mandate it serves (Core II/III/VIII clause) or `none` |
| `disposition` | `keep` (mandated, R-01/R-07) or `remove` (speculative/decorative per FR-005) |

**Rules**

- Every entry must have a `justification` or `disposition: remove`; zero unmapped concepts at delivery (SC-003).
- Inventory is produced during slices 1–2 and updated per slice; it is evidence, not shipped runtime code.

## Lifecycle / State Transitions (preserved, not redesigned)

Request and stream lifecycles already exist in the runtime and are **preserved exactly** (FR-006):

- Request: prepared (fail-fast validation, option layering) → compiling (protocol lowering) → executing/streaming → terminal `finish` | structured `error` | `cancelled`. Illegal transitions (e.g. emitting events after a terminal state) fail explicitly via normalized `AIError`, never silently.
- Tool loop: step_start → tool_calls → tool_results → step_finish, repeatable until finish/max-steps; cancellation releases iterator/subscription resources deterministically (FE13/AI04 fixtures pin this).
- No new states, events, or transitions are introduced by this feature; any discovered implicit-boolean lifecycle in scope is made explicit only where Core VIII requires it and fixtures prove equivalence.

## Persistence

None. The package persists nothing; credentials are resolved lazily at request time and wrapped redacted; no tokens or handles are stored by SDK code.

## Appendix: Module Boundary Record (T006)

One record per module area under `packages/ai/src/`, per `data-model.md` Module fields. Dependency direction points only from volatile layers toward stable contracts; `core/` is the stable contract leaf and no cycles exist. Entry files are the declared public entry points (explicit export map, `contracts/public-surface.md`) and are the only reachable surfaces; internals are package-private.

| Module | path | responsibility | owner | publicEntry | nonResponsibilities | allowedDependencies |
|--------|------|----------------|-------|-------------|---------------------|---------------------|
| Canonical contracts / schemas | `packages/ai/src/core/*.ts` | Own schema-first canonical contract definitions (LLMRequest, Message, Media.Asset, StreamEvent, AIError, Usage, parts, options, tool defs) via Effect Schema; single source of truth for each contract name | AI SDK domain (packages/ai) | Re-exported through entry surfaces (`index.ts`, `effect.ts`, `internal.ts`); no direct consumer import of `core/...` paths (Core VIII information hiding) | Network I/O, provider/API composition, wire-protocol lowering, stream/runtime execution, UI/DOM | None (leaf; imports no other `packages/ai/src/` area) |
| Provider & API composition | `packages/ai/src/registry/provider.ts`, `packages/ai/src/registry/api.ts` | Data-driven `Provider.make(...)` / `Api.make(...)` / `api.with(...)` composition; providers and wire protocols built from plain config records | AI SDK domain (packages/ai) | `@openagent/ai/providers` (via `providers.ts`), `@openagent/ai/apis` (via `apis.ts`) | Schema definition (core/), stream/execution runtime (runtime/), public root surface | `core/` |
| Built-in provider factories | `packages/ai/src/providers/*.ts` | Concrete provider factories (`openai`, `anthropic`, `google`, `openaiCompatible`, `anthropicCompatible`) built via `Provider.make` | AI SDK domain (packages/ai) | `@openagent/ai/providers` | Wire-protocol API construction (apis/), stream transport | `core/`, `registry/` |
| Wire-protocol APIs | `packages/ai/src/apis/*.ts` (+ `apis/shared/*`) | Built-in wire protocols by name (`ChatCompletions`, `Responses`, `Messages`, `Gemini`) via `Api.make`/`api.with`; protocol lowering and compile paths | AI SDK domain (packages/ai) | `@openagent/ai/apis` | Provider factory construction (providers/), root Promise surface | `core/`, `registry/` |
| Runtime execution | `packages/ai/src/runtime/*.ts` | Request executor, tool loop, Promise/Effect clients, structured output, stream transport/results; request compile → execute → terminal lifecycle | AI SDK domain (packages/ai) | `@openagent/ai` root (via promise-client), `@openagent/ai/effect` (via effect-client), `@openagent/ai/internal` (via executor) | Schema definition, provider/API factories | `core/`, `registry/`, `apis/`, `providers/` |
| Public root surface | `packages/ai/src/index.ts` | Stable plain Promise/AsyncIterable API; zero Effect leakage; compiled request + Secret redaction | AI SDK domain (packages/ai) | `@openagent/ai` | Effect service internals, provider factory details | `core/`, `runtime/` |
| Effect surface | `packages/ai/src/effect.ts` | Full Effect/Stream API backed by `AI` service and `RequestExecutor` | AI SDK domain (packages/ai) | `@openagent/ai/effect` | Root plain-Promise facade | `core/`, `runtime/` |
| Internal surface | `packages/ai/src/internal.ts` | Advanced-unstable `RequestExecutor` machinery for package-internal composition only | AI SDK domain (packages/ai) | `@openagent/ai/internal` (advanced-unstable) | Must never be imported by `apps/sidecar` or `apps/desktop` | `core/`, `runtime/` |
| Testing surface | `packages/ai/src/testing.ts` (+ `testing/*`) | Deterministic harness (`TestLLM`, `TestAI`, `compileRequest`, echo API); offline fixtures, no live credentials | AI SDK domain (packages/ai) | `@openagent/ai/testing` | Production request execution | `core/` |

**Dependency-direction rule**: `core/` ← `registry/` ← `providers/`/`apis/` ← `runtime/` ← entry surfaces; no area imports a more volatile layer; entry surfaces import only their backing module(s). Deep `packages/ai/src/...` imports are forbidden (Core VIII).
