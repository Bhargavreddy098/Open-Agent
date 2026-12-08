# Implementation Plan: Core Text Wire Protocols, Tool Loops, Structured Output, and Prompt Caching

**Branch**: `002-text-protocols-tools-caching` | **Date**: 2026-12-08 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/spec.md)

**Input**: Feature specification from `specs/002-text-protocols-tools-caching/spec.md`, aligned with [TARGET_API.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/docs/TARGET_API.md) and [constitution.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/.specify/memory/constitution.md).

## Summary

Extend `@openagent/ai` (`packages/ai`) with the four core HTTP/SSE language wire protocols (`ChatCompletions`, `Responses`, `Messages`, `Gemini`) exported from `@openagent/ai/apis`, the five core providers (`openai`, `anthropic`, `google`, `openaiCompatible`, `anthropicCompatible`, plus `Provider`) exported from `@openagent/ai/providers`, multi-step tool orchestration (`tool()`, `ai.loop`, `ai.collect`), schema-validated structured output (`ai.object` and `schema` on `generate`, `stream`, `loop`), and prompt caching wire markers & usage normalization (`cache: "auto"`, `"none"`, granular `CachePolicy`, `ttl`, and manual `CacheHint`s) across both `@openagent/ai` (Promise/`AsyncIterable`) and `@openagent/ai/effect` (`Effect`/`Stream`) surfaces, verified offline via `compileRequest` and mock `fetch` SSE/JSON fixture suites.

## Technical Context

**Language/Version**: TypeScript (`strict: true`, `exactOptionalPropertyTypes: true`, `noUncheckedIndexedAccess: true`, zero `any`, ESM-only `"type": "module"`) running on Bun `1.4.5` (Node `v24.19.0` compatible)  
**Primary Dependencies**: `effect`, `@effect/platform`, `@effect/platform-node` (existing Feature 01 dependencies; zero new third-party runtime dependencies—Standard Schema + Standard JSON Schema supported via duck-typed `"~standard"` adapter)  
**Storage**: N/A (stateless request compilation; in-memory step/message state within `ai.loop` and `ai.collect`)  
**Testing**: `bun test` (offline deterministic fixture tests using `compileRequest`, mock `fetch` SSE/JSON streams, `TestLLM`/`TestAI`, lightweight Standard Schema + Standard JSON Schema fixtures, and compile-time `tsc` `.d.ts` boundary tests)  
**Target Platform**: Bun / Node.js local TypeScript runtime (UI-agnostic, zero DOM/browser-only globals, zero Tauri/Rust coupling)  
**Project Type**: Monorepo TypeScript library package (`packages/ai` -> `@openagent/ai`)  
**Performance Goals**: True incremental SSE chunk streaming without full-body buffering in `RequestExecutor`; concurrent per-step tool execution; zero outbound `fetch` calls on invalid pre-flight requests  
**Constraints**: Zero Effect type leakage on `@openagent/ai` root (`dist/index.d.ts`), `@openagent/ai/apis`, or `@openagent/ai/providers`; ESM-only ES6+; `async`/`await` + explicit `try`/`catch`/`finally` with `unknown` narrowing outside Effect internals; strict Feature 02 vertical slice (no compaction, freeform tools, WebSocket Responses transport, media generation implementations, extra providers beyond the core 5, or Tauri/sidecar/React UI)  
**Scale/Scope**: Single package (`packages/ai`) growing from 4 to 6 subpath exports (`.`, `./effect`, `./internal`, `./testing`, `./apis`, `./providers`) with dedicated protocol, provider, tool loop, structured output, caching, and type-boundary test suites

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Gate Requirement | Pre-Design | Post-Design | Verification |
|---|---|---|---|---|
| **I. AI SDK Execution Environment** | Uses `@openagent/ai` scope (no `@opencode/ai`), runs in Bun/Node TypeScript runtime, zero WebView/React/Tauri dependencies | PASS | PASS | `packages/ai/package.json` + `scripts/lint.ts` UI/Tauri import checks |
| **II. AI SDK Core Invariants** | UI-agnostic `packages/ai`; dual surface (zero Effect types leaked on `.` vs full `Effect`/`Stream` on `./effect`); schema-first contracts (Effect Schema, Standard Schema + Standard JSON Schema, raw JSON Schema); `Provider.make`/`Api.make`/`api.with`; plain model records; 12-kind `AIError` fail-fast pre-flight; 4-stage option precedence; `cache: "auto"` default; `Secret` redaction | PASS | PASS | Verified across [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md), `contracts/*`, and `root-no-effect.test.ts` |
| **III. Modern ES6+, TS & Error Handling** | ESM-only, `strict: true`, zero `any`, `async`/`await` + `try`/`catch`/`finally` (`unknown` narrowing, `Error` `cause`) outside Effect internals, no `var`/`require`/silent `catch {}` | PASS | PASS | `bun run typecheck` + `bun run lint` (`scripts/lint.ts`) |
| **IV. Native React & Tailwind CSS** | N/A for Feature 02 (React UI explicitly out of scope; `packages/ai` strictly prohibited from importing React) | PASS | PASS | Zero `react` imports or dependencies in `packages/ai` |
| **V. Rust (Tauri v2) Shell** | N/A for Feature 02 (Rust/Tauri shell explicitly out of scope; `packages/ai` has zero Tauri bindings) | PASS | PASS | Zero `@tauri-apps/*` or Rust files touched in Feature 02 |
| **VI. Fixture-First Testing & Vertical Slice** | Offline deterministic fixture tests (`compileRequest`, mock `fetch` SSE/JSON streams, `TestLLM`); no live API keys required; no compaction, freeform tools, WebSocket transport, extra providers, or media implementations | PASS | PASS | Strictly scoped to Feature 02; `bun test` offline deterministic |

*Post-Design Re-evaluation*: All 6 gates pass with zero violations and zero deferred workarounds. `RequestExecutor` streaming upgrade preserves middleware isolation (`executorWide -> scoped/explicit`) and `AbortSignal` cleanup across incremental SSE streams.

## Project Structure

### Documentation (this feature)

```text
specs/002-text-protocols-tools-caching/
├── plan.md                                  # This file (/speckit-plan output)
├── research.md                              # Phase 0 design decisions & rationale
├── data-model.md                            # Phase 1 schemas, replay fields, & loop state machine
├── quickstart.md                            # Phase 1 offline validation scenarios & commands
├── contracts/                               # Phase 1 public & wire protocol contracts
│   ├── apis-and-providers-api.md            # @openagent/ai/apis & @openagent/ai/providers contracts
│   ├── tools-loop-and-structured-api.md     # tool(), ai.loop, ai.collect, ai.object / schema contracts
│   └── caching-and-wire-mapping.md          # Caching breakpoints, error mapping, & includeRaw rules
├── checklists/
│   └── requirements.md                      # Spec quality validation checklist
└── tasks.md                                 # Phase 2 output (/speckit-tasks - not created here)
```

### Source Code (repository root)

```text
packages/ai/
├── package.json                             # Add "./apis" and "./providers" exports alongside existing 4
└── src/
    ├── index.ts                             # Add tool, ai.loop, ai.collect, ai.object + types (zero Effect)
    ├── effect.ts                            # Add tool, ai.loop, ai.collect, ai.object + Effect tool/schema types
    ├── public-types.ts                      # Plain TS interfaces for Tool, ToolChoice, Loop, Collect, AIError.partial
    ├── apis.ts                              # "./apis" entrypoint: ChatCompletions, Responses, Messages, Gemini
    ├── providers.ts                         # "./providers" entrypoint: openai, anthropic, google, openaiCompatible, anthropicCompatible, Provider
    ├── testing.ts                           # compileRequest delegating to protocol compiler when present
    ├── core/
    │   ├── errors.ts                        # Extend AIError with optional partial + provider/stream error helpers
    │   ├── schema-adapter.ts                # Effect Schema, duck-typed Standard Schema + Standard JSON Schema, raw JSON Schema
    │   ├── tool.ts                          # tool(), tools array/dict normalization, duplicate/name/toolChoice validation
    │   ├── stream-event.ts                  # Add step-start, step-finish, tool-result, finish.object
    │   └── request.ts                       # Extend LLMRequest / RequestInput with tools, toolChoice, schema; protocol compile hook
    ├── registry/
    │   └── api.ts                           # Add optional compile handler registration (WeakMap) for compileRequest parity
    ├── runtime/
    │   ├── ai-service.ts                    # Streaming ReadableStream bridge in makeExecutorFetch + Effect loop, collect, object, schema
    │   └── promise-client.ts                # Promise/AsyncIterable loop, collect, object, schema wrappers + AIError.partial
    ├── apis/
    │   ├── shared/
    │   │   ├── sse.ts                       # Incremental Web ReadableStream SSE line/event parser with clean cancellation
    │   │   ├── error-map.ts                 # HTTP & mid-stream SSE error normalization (incl. Anthropic invalid-reasoning)
    │   │   ├── cache.ts                     # Anthropic 4-breakpoint placement + OpenAI prompt_cache_retention/options mapping
    │   │   └── compile-helpers.ts           # Shared endpoint joining, auth/query/body layering, media & replay checks
    │   ├── chat-completions.ts              # ChatCompletions compile + SSE stream parser
    │   ├── responses.ts                     # Responses compile + SSE stream parser (store: false default, reasoning replay)
    │   ├── messages.ts                      # Messages compile (max_tokens default 4096) + SSE stream parser (thinking signatures)
    │   └── gemini.ts                        # Gemini compile + SSE stream parser (thoughtSignature replay)
    └── providers/
        ├── openai.ts                        # openai() via Provider.make([Responses, ChatCompletions])
        ├── anthropic.ts                     # anthropic() via Provider.make(Messages)
        ├── google.ts                        # google() via Provider.make(Gemini)
        ├── openai-compatible.ts             # openaiCompatible() via Provider.make + api.with + requireBaseURL: true
        └── anthropic-compatible.ts          # anthropicCompatible() via Provider.make + api.with + requireBaseURL: true
```

### Test Layout (`packages/ai/test/`)

```text
packages/ai/test/
├── unit/
│   ├── schema-tool.test.ts                  # Effect Schema, Standard Schema (+missing JSON Schema error), raw JSON Schema, toolChoice
│   ├── caching.test.ts                      # Anthropic 4-breakpoint cap (>4 manual fail-fast, auto/granular/ttl), OpenAI retention/ttl
│   ├── protocol-chat-completions.test.ts    # ChatCompletions compileRequest + SSE streaming + includeRaw + errors
│   ├── protocol-responses.test.ts           # Responses compileRequest + SSE streaming + encrypted reasoning replay + errors
│   ├── protocol-messages.test.ts            # Messages compileRequest (max_tokens default 4096) + thinking signatures + invalid-reasoning
│   └── protocol-gemini.test.ts              # Gemini compileRequest + SSE streaming + thoughtSignature replay + cached tokens
├── integration/
│   ├── providers.test.ts                    # All 5 core providers, lazy env keys, apiKey: false, requireBaseURL, mock fetch
│   ├── tool-loop.test.ts                    # ai.loop + ai.collect (Promise & Effect): steps, concurrent tools, invalid JSON, errors, until, length, forced toolChoice step 1, abort
│   └── structured-output.test.ts            # ai.object & schema on generate/stream/loop (standalone & mixed tools), AIError.partial
└── types/
    ├── root-no-effect.test.ts               # Extend .d.ts & compile assertions for tool, loop, collect, object, apis, providers
    └── tool-choice.test.ts                  # Compile-time toolChoice name checking with tool() arrays & dictionaries
```

**Structure Decision**: Organize wire protocols cleanly under `packages/ai/src/apis/` (with shared SSE/error/cache/compile utilities under `apis/shared/`) and core provider factories under `packages/ai/src/providers/`, while keeping schema adaptation, tool normalization, and structured output orchestration in `packages/ai/src/core/` and `packages/ai/src/runtime/` so both `@openagent/ai` and `@openagent/ai/effect` share one deterministic execution engine.

## Architecture & Module Design Notes

1. **Incremental Streaming in `RequestExecutor` (`src/runtime/ai-service.ts`)**:
   - Upgrade `makeExecutorFetch` to expose `res.stream` (`Effect` `Stream<Uint8Array>`) through a Web `ReadableStream<Uint8Array>` instead of buffering `res.arrayBuffer`.
   - Cancellation from the consumer (`reader.cancel()` / `for await...of` `break` / `AbortSignal`) interrupts the underlying Effect stream fiber cleanly in `finally` without leaking handles.

2. **Compile-Time & Runtime Parity (`src/registry/api.ts` + `src/apis/*`)**:
   - Each of the 4 wire protocols provides a pure `compile(request, model, { redactSecrets })` function registered alongside its `stream(request, model, ctx)` handler via `Api.make` / `apiCompileRegistry`.
   - `compileRequest` in `@openagent/ai/testing` resolves the protocol compiler when present (with `redactSecrets: true`) and falls back to `compileRequestInternal` for custom `Api.make` protocols (such as `echoApi`).
   - `api.with(...)` preserves the compiled handler binding automatically so `openaiCompatible` and `anthropicCompatible` inherit full protocol compilation and streaming behavior cleanly.

3. **Tool Loop & Concurrent Ordered Execution (`src/runtime/ai-service.ts` + `src/runtime/promise-client.ts`)**:
   - `ai.loop` runs on Effect (`Stream.unwrap` / `Effect.forEach(..., { concurrency: "unbounded" })`) inside `ai-service.ts`, and `promise-client.ts` exposes it as an `AsyncIterable<StreamEvent>` through the existing queue-backed stream bridge with linked `AbortController`.
   - Tool calls within a single step execute concurrently (`Effect.forEach` with unbounded concurrency, passing the active step `AbortSignal`), collect results indexed by position, and emit `tool-result` events and `Message.tool(...)` parts in exact original declaration order.
   - Forced `toolChoice` (`{ type: "tool", name }` or `"required"`) is preserved on step 1 and rewritten to `"auto"` from step 2 onward.

4. **Structured Output Hidden Tool Pipeline (`src/core/schema-adapter.ts` + `src/runtime/ai-service.ts`)**:
   - Injects a collision-safe hidden tool (`__openagent_structured_output__`) derived from `schema` into the compiled step request.
   - `generate`, `stream`, `object`, and tool-free `loop` force the hidden tool; `loop` with normal `tools` leaves `toolChoice` at `"auto"` (or step-1 user `toolChoice`).
   - On decode failure or missing hidden tool call, constructs `AIError` with `partial: { message, usage?, finish }` and skips executing peer tools in that step.
   - On decode success, converts standalone hidden calls to a JSON `TextPart` in `message`, or retains the hidden call with a `{ ok: true }` `ToolResultPart` when normal tools also ran in the same `loop` step before stopping the loop.

5. **Lint & Boundary Compliance**:
   - All new files under `src/apis/`, `src/providers/`, `src/apis.ts`, and `src/providers.ts` will use `async`/`await` + `try`/`catch`/`finally` (never `.then()`) and zero `any`, keeping `scripts/lint.ts` green without weakening any lint checks.

## Complexity Tracking

> No Constitution Check violations exist; table intentionally empty.

| Violation | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| None | N/A | N/A |
