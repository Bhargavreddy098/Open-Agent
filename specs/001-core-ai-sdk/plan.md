# Implementation Plan: Core `@openagent/ai` SDK Runtime & Testing Harness

**Branch**: `001-core-ai-sdk` | **Date**: 2026-12-07 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/spec.md)

**Input**: Feature specification from `specs/001-core-ai-sdk/spec.md`, aligned with [TARGET_API.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/docs/TARGET_API.md) and [constitution.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/.specify/memory/constitution.md).

## Summary

Establish the Bun monorepo workspace with `packages/ai` (`@openagent/ai`) as an ESM-only, strict TypeScript core AI SDK. The package implements canonical Effect Schema contracts (`LLMRequest`, `GenerationOptions`, `Message`, `Media.Asset`/`Media.Source`, `StreamEvent`, `Usage`, `Finish`, `AIError` with 12 `details.kind` variants), redacted `Secret` credentials, origin-isolated `RequestExecutor` middleware, 4-stage option precedence (`portable -> affinity -> native -> http`), data-driven `Provider.make`/`Provider.apiKey`/`Api.make`/`api.with` builders with fail-fast capability checks, dual public surfaces (`@openagent/ai` Promise/`AsyncIterable` root with zero Effect leakage and `@openagent/ai/effect` Effect/`Stream` API), `@openagent/ai/internal` (`RequestExecutor`), and `@openagent/ai/testing` (`TestLLM`, `TestAI`, `compileRequest`, plus an in-memory echo `Api.make` test protocol).

## Technical Context

**Language/Version**: TypeScript (`strict: true`, zero `any`, ESM-only `"type": "module"`) running on Bun `1.4.5` (Node `v24.19.0` compatible `node:fs/promises` lazy import for `ai.file`/`ai.write`)  
**Primary Dependencies**: `effect`, `@effect/platform`, `@effect/platform-node` (for Effect `FileSystem` compatibility in tests/consumers; zero React, DOM, or Tauri dependencies)  
**Storage**: N/A (in-memory lazy `Media.Asset` decode cache; on-demand file read/write via `node:fs/promises` on root surface or Effect `FileSystem` on Effect surface)  
**Testing**: `bun test` (offline deterministic fixture tests, `TestLLM`/`TestAI`/`compileRequest`, mock `fetch`, echo `Api.make` protocol, and compile-time `tsc` type-boundary tests for zero Effect leakage)  
**Target Platform**: Bun / Node.js local TypeScript runtime (UI-agnostic, zero DOM/browser-only APIs, zero Tauri/Rust coupling)  
**Project Type**: Monorepo TypeScript library package (`packages/ai` -> `@openagent/ai`)  
**Performance Goals**: Zero network I/O on invalid/unsupported requests (fail-fast pre-dispatch validation); single-flight lazy caching on `Media.Asset` materialization; streaming chunk pass-through without buffering full payloads unnecessarily  
**Constraints**: Zero Effect type leakage on `@openagent/ai` root; zero credential leakage (`Secret` redaction + origin-isolated middleware on third-party `Media.url`); ESM-only modern ES6+; `async`/`await` + explicit `try`/`catch`/`finally` with `unknown` narrowing outside Effect internals; strict vertical slice (no real provider wire protocols, `ai.loop`, `ai.object`, caching markers, compaction, or Tauri/React)  
**Scale/Scope**: Single core SDK package (`packages/ai`) with 4 subpath exports (`.`, `./effect`, `./internal`, `./testing`) and comprehensive offline unit/integration/type-boundary test suites

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Gate Requirement | Pre-Design | Post-Design | Verification |
|---|---|---|---|---|
| **I. AI SDK Execution Environment** | Package uses `@openagent/ai` scope (no `@opencode/ai`), executes in Bun/Node TypeScript runtime, zero WebView/Tauri/React assumptions | PASS | PASS | `packages/ai/package.json` name `@openagent/ai`; zero UI/Tauri imports |
| **II. AI SDK Core Invariants** | UI-agnostic `packages/ai`; dual surface (zero Effect types on `.` vs full Effect/`Stream` on `./effect`); schema-first contracts; `Provider.make`/`Api.make`/`api.with`; plain model records; fail-fast `AIError`; 4-stage precedence; `cache: "auto"` default; `Secret` + origin-isolated middleware | PASS | PASS | Verified across [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) and `contracts/*` |
| **III. Modern ES6+, TS & Error Handling** | ESM-only (`"type": "module"`), `strict: true`, zero `any`, `async`/`await` + `try`/`catch`/`finally` (`unknown` narrowing, `Error` `cause`) outside Effect internals, no `var`/`require`/silent `catch {}` | PASS | PASS | `tsconfig.base.json` (`strict: true`), lint & static boundary checks |
| **IV. Native React & Tailwind CSS** | N/A for Feature 01 (React UI explicitly out of scope; `packages/ai` strictly prohibited from importing React) | PASS | PASS | Zero `react` dependencies in `packages/ai` |
| **V. Rust (Tauri v2) Shell** | N/A for Feature 01 (Rust/Tauri shell explicitly out of scope; `packages/ai` has zero Tauri bindings) | PASS | PASS | Zero `@tauri-apps/*` or Rust files in Feature 01 |
| **VI. Fixture-First Testing & Vertical Slice** | Offline deterministic tests (`TestLLM`, `TestAI`, `compileRequest`, mock `fetch`, echo `Api.make`); no speculative providers, `ai.loop`, `ai.object`, caching markers, or compaction | PASS | PASS | Strictly scoped to Feature 01 contracts & offline `bun test` |

*Post-Design Re-evaluation*: All 6 gates pass with zero violations and zero deferred workarounds. `AI.layer` composes via `Layer.provideMerge` without hiding `RequestExecutor.Service`.

## Project Structure

### Documentation (this feature)

```text
specs/001-core-ai-sdk/
├── plan.md                              # This file (/speckit-plan output)
├── research.md                          # Phase 0 design decisions & rationale
├── data-model.md                        # Phase 1 canonical schemas & state transitions
├── quickstart.md                        # Phase 1 runnable validation scenarios
├── contracts/                           # Phase 1 public API & test harness contracts
│   ├── root-promise-api.md              # @openagent/ai Promise & AsyncIterable contract
│   ├── effect-api.md                    # @openagent/ai/effect Effect & Stream contract
│   ├── internal-executor-api.md         # @openagent/ai/internal RequestExecutor contract
│   └── testing-api.md                   # @openagent/ai/testing & Echo API contract
├── checklists/
│   └── requirements.md                  # Spec quality validation checklist
└── tasks.md                             # Phase 2 output (/speckit-tasks - not created here)
```

### Source Code (repository root)

```text
package.json                             # Bun workspace root ("workspaces": ["packages/*"], root scripts)
tsconfig.base.json                       # Shared strict ESM TypeScript config (strict: true, zero any)
bun.lock                                 # Bun lockfile

packages/
└── ai/
    ├── package.json                     # @openagent/ai with exports: ".", "./effect", "./internal", "./testing"
    ├── tsconfig.json                    # Extends ../../tsconfig.base.json (no DOM/React/Tauri libs)
    ├── src/
    │   ├── index.ts                     # "." Promise + AsyncIterable facade (zero Effect type leakage)
    │   ├── effect.ts                    # "./effect" Effect + Stream public surface
    │   ├── internal.ts                  # "./internal" RequestExecutor exports
    │   ├── testing.ts                   # "./testing" TestLLM, TestAI, compileRequest exports
    │   ├── core/
    │   │   ├── secret.ts                # Secret redacted wrapper & lazy resolution
    │   │   ├── errors.ts                # AIError, 12 details.kind variants, isRetryable, reason classes
    │   │   ├── options.ts               # GenerationOptions, HttpOptions, CacheSetting, 4-stage layering
    │   │   ├── media.ts                 # Media.Source, Media.Asset, lazy cache, sniffing, FS bridges
    │   │   ├── message.ts               # Message schemas & text/reasoning/toolCalls helpers
    │   │   ├── stream-event.ts          # StreamEvent, Usage, Finish canonical schemas
    │   │   └── request.ts               # LLMRequest normalization, capability checks & compileRequest
    │   ├── registry/
    │   │   ├── api.ts                   # Api.make, api.with, Echo test API protocol
    │   │   └── provider.ts              # Provider.make, Provider.apiKey, kind-gated model records
    │   ├── runtime/
    │   │   ├── executor.ts              # RequestExecutor service, timeouts, origin-isolated middleware
    │   │   ├── ai-service.ts            # AI.Service, AI.layer (provideMerge-ready), AI.fetchLayer, AI.layerWith
    │   │   └── promise-client.ts        # AI.make({ fetch?, middleware? }), dispose(), async/await bridge
    │   └── testing/
    │       ├── test-llm.ts              # TestLLM (testLayer, push, always, serve, requests, wait, gate, helpers)
    │       ├── test-ai.ts               # TestAI (layer, make)
    │       └── echo-api.ts              # In-memory/echo Api.make test protocol
    └── test/
        ├── unit/
        │   ├── secret.test.ts           # Redaction (String, JSON, console.log), lazy env, apiKey: false
        │   ├── errors.test.ts           # All 12 details.kind variants, isRetryable, reason mapping
        │   ├── options-compile.test.ts  # 4-stage option precedence, cache: "auto", prompt vs messages
        │   ├── media.test.ts            # bytes/base64/url/ref/file, lazy cache, chunks, node:fs & Effect FS
        │   ├── provider-api.test.ts     # Provider.make, Api.make, api.with, kind-gated UnsupportedOperation
        │   └── executor-middleware.test.ts # Origin isolation on 3rd-party Media.url vs provider origin
        ├── integration/
        │   ├── echo-pipeline.test.ts    # End-to-end compileRequest -> RequestExecutor -> Echo API (both surfaces)
        │   ├── promise-client.test.ts   # AI.make, dispose() idempotency, in-flight abort, post-dispose AIError
        │   └── test-harness.test.ts     # TestLLM queue/fallback/wait/gate/failAfter/hangAfter & TestAI
        └── types/
            ├── root-no-effect.test.ts   # Compile-time & .d.ts check: zero Effect types leaked on @openagent/ai
            └── provider-kinds.test.ts   # Compile-time type checks for kind-gated provider accessors & native opts
```

**Structure Decision**: Bun monorepo workspace starting with `packages/ai` (`@openagent/ai`), organizing `src/` cleanly into `core/` (schemas & pure compilation), `registry/` (`Api` & `Provider` builders), `runtime/` (`RequestExecutor`, `AI` Effect service, Promise client facade), and `testing/` (`TestLLM`, `TestAI`, `echo-api`), with unit, integration, and compile-time type-boundary tests under `packages/ai/test/`.

## Architecture & Module Design Notes

1. **Promise Facade Isolation (`src/index.ts` & `src/runtime/promise-client.ts`)**:
   - Uses `ManagedRuntime.make(...)` internally inside `src/runtime/promise-client.ts`; none of the internal Effect symbols are re-exported or referenced in public type signatures of `src/index.ts`.
   - Every async operation (`text`, `generate`, `stream`, `bytes`, `base64`, `dataUrl`, `chunks`, `materialize`, `file`, `write`) executes via `async`/`await` + `try`/`catch`/`finally` with `unknown` narrowing and `AIError` normalization.
   - `stream` and `chunks` bridge via `AsyncIterable` + `AbortController`, ensuring fiber interruption and cleanup in `finally` when the consumer `break`s early or aborts via `AbortSignal`.
   - `dispose()` transitions client state to `"disposed"` immediately, aborts active request `AbortController`s, and invokes `runtime.dispose()` idempotently.

2. **Layer Composability (`src/runtime/ai-service.ts`)**:
   - `AI.layer` has type `Layer.Layer<AI.Service, never, RequestExecutor.Service>` so callers compose with `Layer.provideMerge` when `Media.write` or `asset.bytes()` also requires `RequestExecutor.Service`.
   - `AI.fetchLayer` combines `AI.layer` and `RequestExecutor.fetchLayer` with `Layer.provideMerge`.
   - `AI.layerWith(executor)` accepts either a `Layer<RequestExecutor.Service>` or middleware-wrapped executor layer and merges it with `AI.layer`.

3. **Origin-Isolated Middleware (`src/runtime/executor.ts` & `src/core/media.ts`)**:
   - Call-scoped middleware lives in a dedicated `FiberRef<ReadonlyArray<HttpMiddleware>>` (and per-call `FetchMiddleware` adapter on the Promise client).
   - Provider API calls attach `{ activeProviderOrigin, scopedMiddleware }` in context so any `Media.url` returned by that call automatically captures `origin` + `middleware` onto `asset.middleware`.
   - When `Media.Asset` downloads a `url`:
     - If `asset.middleware` is set (either provider-origin capture or explicit `Media.url(url, { middleware })`), run `executorWideMiddleware` -> `asset.middleware`.
     - If `asset.middleware` is unset (third-party CDN or presigned URL), run **only** `executorWideMiddleware`, bypassing the active call-scoped `FiberRef` middleware completely.

## Complexity Tracking

> No Constitution Check violations exist; table intentionally empty.

| Violation | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| None | N/A | N/A |
