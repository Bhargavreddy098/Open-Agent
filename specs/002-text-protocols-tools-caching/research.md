# Research & Technical Decisions: Feature 02 (`002-text-protocols-tools-caching`)

**Date**: 2026-12-08 | **Feature**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/spec.md)

## 1. Zero-Dependency Standard Schema + Standard JSON Schema Adapter

- **Decision**: Implement a duck-typed Standard Schema v1 (`"~standard"`) and Standard JSON Schema v1 (`"~standard".jsonSchema`) adapter in `packages/ai/src/core/schema-adapter.ts` alongside Effect Schema (`Schema.isSchema` + `JSONSchema.make`) and raw JSON Schema plain objects, with zero runtime dependencies on `zod`, `valibot`, or `arktype`.
- **Rationale**: Keeps `@openagent/ai` lightweight and dependency-free while supporting Zod 4.2+, ArkType 2.1.28+, `@valibot/to-json-schema`, and offline mock Standard Schema fixtures identically. Inspecting `"~standard".jsonSchema.input` / `.output` fails immediately with `AIError` (`invalid-request`) when a Standard Schema lacks Standard JSON Schema.
- **Alternatives Considered**:
  - Adding `zod` as a peer/dev dependency: rejected to avoid coupling core SDK behavior or inflating install size.

## 2. Shared Protocol `compile` + `stream` Pipeline via `Api` Registry

- **Decision**: Extend `packages/ai/src/registry/api.ts` with an internal `apiCompileRegistry` (`WeakMap<ApiDescriptor, ApiCompileFn>`) alongside `apiStreamRegistry` so `compileRequest(input)` from `@openagent/ai/testing` delegates to the protocol's compiler (with `redactSecrets: true`), while live/mock `fetch` streaming invokes the exact same compiler (with `redactSecrets: false`).
- **Rationale**: Eliminates logic duplication between offline `compileRequest` assertions and runtime HTTP dispatch, guarantees 100% parity between compiled test snapshots and sent wire payloads, and preserves plain serializability of `ApiDescriptor` and `ModelRecord`.
- **Alternatives Considered**:
  - Separate `compileRequest` switch statement in `testing.ts`: rejected because protocol compilation rules (endpoints, cache breakpoints, hidden structured-output tools) would duplicate and drift.

## 3. True Incremental HTTP/SSE Streaming in `RequestExecutor`

- **Decision**: Update `makeExecutorFetch` in `packages/ai/src/runtime/ai-service.ts` to bridge `HttpClientResponse.stream` (`Effect` `Stream<Uint8Array>`) into a lazy Web `ReadableStream<Uint8Array>` rather than buffering `res.arrayBuffer`, wiring `AbortSignal` and `http.timeout` (`total`, `headers`, `chunk`) cancellation directly to stream termination.
- **Rationale**: Feature 01 buffered `arrayBuffer` for the simple Echo JSON endpoint; real SSE protocols (`ChatCompletions`, `Responses`, `Messages`, `Gemini`) require incremental chunk delivery, early stream abort (`break` / `AbortSignal`), and per-chunk timeouts.
- **Alternatives Considered**:
  - Bypassing `RequestExecutor` inside wire protocols: rejected because Constitution Principle II requires all HTTP calls to flow through `RequestExecutor` so executor-wide and call-scoped middleware apply uniformly.

## 4. Invalid JSON Tool Arguments Representation

- **Decision**: When an SSE tool-call stream finishes with arguments that fail `JSON.parse`, attach an internal non-enumerable marker (or `WeakSet` / symbol tag) carrying `{ raw, error }` onto the emitted `ToolCallPart` / `tool-call` event without crashing the stream. `ai.loop` checks this marker before running `execute` and feeds a structured error `tool-result` (`isError: true`) back to the model.
- **Rationale**: Distinguishes malformed JSON arguments (e.g. `"{bad"`) from legitimately valid JSON-string tool inputs (e.g. `"\"hello\""`), keeps `JSON.stringify` of `ToolCallPart` clean, and lets single-turn `ai.stream` complete while enabling `ai.loop` retry feedback.
- **Alternatives Considered**:
  - Throwing `AIError` inside the wire stream parser: rejected because `TARGET_API.md` and `FR-008` require malformed JSON tool arguments to return as an error `tool-result` so the model can recover on the next loop step.

## 5. Structured Output Hidden Tool Mechanics

- **Decision**: Implement `schema` / `ai.object` by injecting a reserved hidden tool (`"__openagent_structured_output__"` with collision avoidance if a user tool shares the prefix) into the compiled tool list:
  - When no user `tools` exist (`generate`, `stream`, `object`, or tool-free `loop`), force `toolChoice` to that hidden tool.
  - When normal user `tools` exist in `ai.loop`, keep `toolChoice` at `"auto"` (or honor step-1 user `toolChoice`, reverting to `"auto"` on step 2+).
  - On step completion, validate the hidden tool's arguments synchronously/async via the schema adapter:
    - Failure (or finishing without calling the hidden tool) throws `AIError` with `partial: { message, usage?, finish }` and skips executing any normal tools in that step.
    - Success converts the hidden `ToolCallPart` into a `TextPart` holding `JSON.stringify(decoded)` when no peer tools ran, or retains the `ToolCallPart` + emits a plain `{ ok: true }` `ToolResultPart` when peer normal tools also executed in that `loop` step, then ends the loop immediately.
- **Rationale**: Ensures consistent cross-protocol structured output across providers without relying on divergent native JSON-schema quirks, while guaranteeing every tool call in multi-tool loop history has a matching `ToolResultPart`.
- **Alternatives Considered**:
  - Provider-specific `response_format` / `output_config.format` lowering: rejected because `TARGET_API.md` explicitly specifies hidden tool call conversion for `schema` and `ai.object` across all protocols.

## 6. Prompt Caching Breakpoint Algorithm (Anthropic `Messages` & OpenAI `ttl`)

- **Decision**:
  - On Anthropic `Messages`: first collect all explicit `CacheHint`s (`tools`, `system`, `messages` parts). If `manualCount > 4`, throw `AIError` (`details.kind: "invalid-request"`) prior to network I/O. If `cache === "none"`, emit only manual markers. Otherwise compute remaining capacity `4 - manualCount` and place `{ type: "ephemeral", ...(ttl ? { ttl } : {}) }` at: (1) last tool (`tools !== false`), (2) first system part (`system !== false`), (3) last distinct system part (`system !== false`), and (4) message target (`messages !== false`: `"auto"` / omitted / `"latest-user-message"` / `"latest-assistant"` / `{ tail: n }`), stopping as soon as 4 total markers are placed.
  - On `Responses` and `ChatCompletions`: `"auto"` emits no inline markers; `affinity` maps to `prompt_cache_key`; `cache.ttl === "24h"` maps to `prompt_cache_retention: "24h"`, and any other `ttl` string maps to `prompt_cache_options: { ttl }`.
  - On `Gemini`: `"auto"` is a no-op; `usageMetadata.cachedContentTokenCount` maps to `Usage.cacheReadInputTokens`.
- **Rationale**: Matches `TARGET_API.md` and Clarification Session 2026-12-08 exactly while enforcing Constitution Principle II fail-fast rules against silent directive drops.
- **Alternatives Considered**:
  - Silently truncating >4 manual hints: rejected per Constitution Principle II and explicit user clarification.

## 7. Root Type Purity Verification (`@openagent/ai`)

- **Decision**: Keep all Effect imports (`Effect`, `Stream`, `Schema`, `JSONSchema`) strictly inside `src/core/`, `src/registry/`, `src/runtime/executor.ts`, `src/runtime/ai-service.ts`, `src/apis/`, `src/providers/`, and `src/effect.ts`. Export zero Effect types from `src/index.ts`, `src/public-types.ts`, `src/apis.ts`, or `src/providers.ts` (note: `src/apis.ts` and `src/providers.ts` expose `ApiDescriptor`/`ProviderFactory` types that are pure plain TypeScript interfaces in `public-types.ts`), and extend `packages/ai/test/types/root-no-effect.test.ts` to cover `tool`, `ai.loop`, `ai.collect`, `ai.object`, `apis`, and `providers`.
- **Rationale**: Preserves zero Effect leakage in `dist/index.d.ts` and passes `scripts/lint.ts` without modifying lint rules.
