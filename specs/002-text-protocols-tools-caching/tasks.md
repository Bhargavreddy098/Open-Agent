---

description: "Actionable, dependency-ordered task list for Feature 02: Core Text Wire Protocols, Tool Loops, Structured Output, and Prompt Caching"
---

# Tasks: Core Text Wire Protocols, Tool Loops, Structured Output, and Prompt Caching

**Input**: Design documents from `/specs/002-text-protocols-tools-caching/`
**Prerequisites**: `plan.md` (required), `spec.md` (required), `research.md`, `data-model.md`, `contracts/`, `quickstart.md`

**Tests**: Deterministic offline test tasks (unit, integration, and compile-time type-boundary tests via `compileRequest`, mock `fetch` SSE/JSON fixtures, and `TestLLM`) are explicitly included per [constitution.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/.specify/memory/constitution.md) Principle VI, [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/spec.md), and [plan.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/plan.md).

**Organization**: Tasks are grouped by user story (`US1`–`US4`) to enable independent implementation and verification of each slice.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: User story label (`[US1]`–`[US4]`) for user story phases only
- Every task includes exact target file paths and explicit [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) `Entity.field` citations where constrained fields are implemented.

## Path Conventions

- SDK package root: `packages/ai/package.json`, `packages/ai/src/`, `packages/ai/test/`
- Public entrypoints: `packages/ai/src/{index,effect,internal,testing,apis,providers}.ts`

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Expose the new package subpath exports and scaffold Feature 02 directories in `packages/ai`.

- [X] T001 Add `./apis` (`./src/apis.ts`) and `./providers` (`./src/providers.ts`) subpath exports while preserving `.`, `./effect`, `./internal`, and `./testing` in `packages/ai/package.json`
- [X] T002 [P] Create directories for wire protocols and core providers (`packages/ai/src/apis/shared`, `packages/ai/src/providers`) in `packages/ai/src/`

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Streaming transport bridge, extended event/error/tool/schema contracts, `Api` compile hook, and shared wire helpers required before any Feature 02 user story runs end-to-end.

**⚠️ CRITICAL**: No user story phase can complete until this foundation is in place.

- [X] T003 Upgrade `makeExecutorFetch` to bridge `HttpClientResponse.stream` into an incremental Web `ReadableStream<Uint8Array>` with `AbortSignal` and `http.timeout` cancellation without full-body buffering in `packages/ai/src/runtime/ai-service.ts`
- [X] T004 [P] Extend `AIError` with optional `AIError.partial` (`{ message, usage?, finish }`) while preserving `AIError.details` (all 12 kinds) and `AIError.isRetryable` per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) in `packages/ai/src/core/errors.ts`
- [X] T005 [P] Extend `StreamEvent` schemas and constructors for `StepStartEvent.type`, `StepStartEvent.step`, `StepFinishEvent.type`, `StepFinishEvent.finish`, `StepFinishEvent.usage`, `StepFinishEvent.message`, `ToolResultEvent.type`, `ToolResultEvent.id`, `ToolResultEvent.name`, `ToolResultEvent.output`, `ToolResultEvent.isError`, `ToolResultEvent.providerExecuted`, and `FinishEvent.object` per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) in `packages/ai/src/core/stream-event.ts`
- [X] T006 [P] Implement `SchemaInput` adapter supporting Effect Schema (`JSONSchema.make`), duck-typed Standard Schema + Standard JSON Schema (`"~standard"`), and raw JSON Schema objects per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) in `packages/ai/src/core/schema-adapter.ts`
- [X] T007 Register optional protocol `compile` handlers (`apiCompileRegistry`, preserved by `api.with(...)`) in `packages/ai/src/registry/api.ts`, and update `compileRequest` / `compileRequestInternal` to delegate to the protocol compiler when present in `packages/ai/src/core/request.ts` and `packages/ai/src/testing.ts`
- [X] T008 [P] Implement shared wire-protocol helpers: incremental SSE line/frame parser (`packages/ai/src/apis/shared/sse.ts`), HTTP + mid-stream error normalizer (`packages/ai/src/apis/shared/error-map.ts`), and endpoint/auth/media/replay/invalid-JSON tool-arg helpers (`packages/ai/src/apis/shared/compile-helpers.ts`)
- [X] T009 Extend plain public TypeScript interfaces (zero Effect types) for `ToolDefinition`, `ExecutableTool`, `ToolChoice`, `LoopStep`, `CollectedResult`, `AIError.partial`, extended `StreamEvent`, `tools`, `toolChoice`, `schema`, and `until` in `packages/ai/src/public-types.ts` (depends on T004, T005, T006)

**Checkpoint**: Foundation ready — user story slices can now be built and verified independently.

---

## Phase 3: User Story 1 - Core Wire Protocols & Provider Entrypoints (Priority: P1) 🎯 MVP

**Goal**: Deliver `ChatCompletions`, `Responses`, `Messages`, and `Gemini` under `@openagent/ai/apis` and `openai`, `anthropic`, `google`, `openaiCompatible`, `anthropicCompatible` (plus `Provider`) under `@openagent/ai/providers`, with HTTP/SSE streaming, normalized `StreamEvent`/`Usage`/`Finish`/`AIError`, `includeRaw: true`, and protocol replay preservation.

**Independent Test**: Run offline `compileRequest` snapshots and mock `fetch` SSE/JSON fixture tests for all 4 protocols and all 5 providers across both `@openagent/ai` and `@openagent/ai/effect`.

### Tests for User Story 1

> **NOTE: Write these tests FIRST and verify they fail before implementation completes.**

- [X] T010 [P] [US1] Write unit tests for `ChatCompletions` (`compileRequest`, SSE deltas, tool calls, `includeRaw: true`, error mapping, `Usage` normalization) in `packages/ai/test/unit/protocol-chat-completions.test.ts`
- [X] T011 [P] [US1] Write unit tests for `Responses` (`compileRequest`, `store: false` default, SSE deltas, encrypted reasoning replay, `includeRaw: true`, error mapping) in `packages/ai/test/unit/protocol-responses.test.ts`
- [X] T012 [P] [US1] Write unit tests for `Messages` (`compileRequest`, `max_tokens: 4096` default, thinking signature replay, `invalid-reasoning` error mapping, `includeRaw: true`) in `packages/ai/test/unit/protocol-messages.test.ts`
- [X] T013 [P] [US1] Write unit tests for `Gemini` (`compileRequest`, SSE deltas, `thoughtSignature` replay, `includeRaw: true`, error mapping) in `packages/ai/test/unit/protocol-gemini.test.ts`
- [X] T014 [P] [US1] Write integration tests for `openai`, `anthropic`, `google`, `openaiCompatible`, and `anthropicCompatible` (lazy env keys, `apiKey: false`, `requireBaseURL: true`, `{ api }` routing, mock `fetch` SSE on both surfaces) in `packages/ai/test/integration/providers.test.ts`

### Implementation for User Story 1

- [X] T015 [P] [US1] Implement `ChatCompletions` compiler and SSE stream parser (`Usage.inputTokens`, `Usage.outputTokens`, `Usage.totalTokens`, `Usage.reasoningTokens`, `Usage.native`, `includeRaw: true`) per `contracts/apis-and-providers-api.md` and [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) in `packages/ai/src/apis/chat-completions.ts`
- [X] T016 [P] [US1] Implement `Responses` compiler (`store: false` default) and SSE stream parser (`ReasoningPart.native` encrypted reasoning replay, `AssistantMessage.native`, `ToolCallPart.native`, `Usage.inputTokens`, `Usage.outputTokens`, `Usage.totalTokens`, `Usage.reasoningTokens`, `Usage.native`) per `contracts/apis-and-providers-api.md` and [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) in `packages/ai/src/apis/responses.ts`
- [X] T017 [P] [US1] Implement `Messages` compiler (`max_tokens: 4096` default or model output limit) and SSE stream parser (`ReasoningPart.signature`, `ReasoningPart.redacted`, `ReasoningPart.native`, `invalid-reasoning` error mapping, `Usage.inputTokens`, `Usage.outputTokens`, `Usage.totalTokens`, `Usage.native`) per `contracts/apis-and-providers-api.md` and [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) in `packages/ai/src/apis/messages.ts`
- [X] T018 [P] [US1] Implement `Gemini` compiler and SSE stream parser (`ReasoningPart.native` `thoughtSignature` replay, `ToolCallPart.native` `thoughtSignature` replay, `Usage.inputTokens`, `Usage.outputTokens`, `Usage.totalTokens`, `Usage.reasoningTokens`, `Usage.native`) per `contracts/apis-and-providers-api.md` and [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) in `packages/ai/src/apis/gemini.ts`
- [X] T019 [US1] Export `@openagent/ai/apis` (`ChatCompletions`, `Responses`, `Messages`, `Gemini`, native option types) per `contracts/apis-and-providers-api.md` in `packages/ai/src/apis.ts` (depends on T015–T018)
- [X] T020 [P] [US1] Implement core providers via `Provider.make` and `api.with` in `packages/ai/src/providers/openai.ts`, `packages/ai/src/providers/anthropic.ts`, `packages/ai/src/providers/google.ts`, `packages/ai/src/providers/openai-compatible.ts`, and `packages/ai/src/providers/anthropic-compatible.ts` (depends on T019)
- [X] T021 [US1] Export `@openagent/ai/providers` (`openai`, `anthropic`, `google`, `openaiCompatible`, `anthropicCompatible`, `Provider`, `SettingsOf`) per `contracts/apis-and-providers-api.md` in `packages/ai/src/providers.ts` (depends on T020)

**Checkpoint**: User Story 1 (MVP) is complete and passes all four protocol unit suites and `providers.test.ts` offline.

---

## Phase 4: User Story 2 - Multi-Step Tool Definition, Execution Loop & Result Collection (Priority: P1)

**Goal**: Deliver `tool()`, ordered `tools` (array or dictionary), compile-time + runtime `toolChoice`, concurrent multi-step `ai.loop`, and `ai.collect` across `@openagent/ai` and `@openagent/ai/effect`.

**Independent Test**: Run `schema-tool.test.ts`, `tool-choice.test.ts`, and `tool-loop.test.ts` offline against scripted multi-step responses verifying schema formats, tool ordering, error recovery, `until`, `length`, forced `toolChoice` step-1 scoping, `AbortSignal`, and `ai.collect`.

### Tests for User Story 2

- [X] T022 [P] [US2] Write unit tests for `tool()` (Effect Schema, duck-typed Standard Schema + Standard JSON Schema, immediate error on Standard Schema missing Standard JSON Schema, raw JSON Schema), `tools` array/dictionary normalization, duplicate/mismatched-key pre-flight failure, and runtime `toolChoice` validation in `packages/ai/test/unit/schema-tool.test.ts`
- [X] T023 [P] [US2] Write compile-time type tests for `toolChoice` tool-name checking with `tool()` arrays and dictionaries in `packages/ai/test/types/tool-choice.test.ts`
- [X] T024 [P] [US2] Write offline integration tests for `ai.loop` and `ai.collect` on both surfaces (`step-start`/`step-finish`, concurrent tool execution with declaration-order `tool-result` emission, invalid JSON argument error feedback, tool throw/output-validation error feedback, `until`, `length` early stop, step-1-only forced `toolChoice`, `AbortSignal` propagation) in `packages/ai/test/integration/tool-loop.test.ts`

### Implementation for User Story 2

- [X] T025 [US2] Implement `ToolDefinition` (`ToolDefinition.name`, `ToolDefinition.description`, `ToolDefinition.parameters`, `ToolDefinition.outputSchema`, `ToolDefinition.cache`), `ExecutableTool` (`ExecutableTool.name`, `ExecutableTool.description`, `ExecutableTool.input`, `ExecutableTool.output`, `ExecutableTool.cache`, `ExecutableTool.execute`), `tool()` constructors, `tools` array/dictionary normalization, and `ToolChoice` pre-flight validation per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) in `packages/ai/src/core/tool.ts` and `packages/ai/src/core/request.ts`
- [X] T026 [US2] Wire `tools` (preserving exact array order) and `toolChoice` lowering across all four wire protocols in `packages/ai/src/apis/chat-completions.ts`, `packages/ai/src/apis/responses.ts`, `packages/ai/src/apis/messages.ts`, and `packages/ai/src/apis/gemini.ts` (depends on T025)
- [X] T027 [US2] Implement Effect `ai.loop` (`LoopStep.message`, `LoopStep.usage`, `LoopStep.finish`, concurrent step tool execution with call-order `tool-result` & `Message.tool` emission, invalid JSON arg feedback, step-1-only forced `toolChoice`, `length`/`until` early stop) and `ai.collect` (`CollectedResult.message`, `CollectedResult.steps`, `CollectedResult.messages`, `CollectedResult.usage`, `CollectedResult.finish`) per `contracts/tools-loop-and-structured-api.md` and [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) in `packages/ai/src/runtime/ai-service.ts` (depends on T025)
- [X] T028 [US2] Implement Promise/AsyncIterable `tool()`, `ai.loop`, and `ai.collect` on `AIClient`, default `ai`, and export them from `@openagent/ai` and `@openagent/ai/effect` per `contracts/tools-loop-and-structured-api.md` in `packages/ai/src/runtime/promise-client.ts`, `packages/ai/src/index.ts`, and `packages/ai/src/effect.ts` (depends on T027)

**Checkpoint**: User Stories 1 and 2 pass independently; full tool loops and `ai.collect` work across all 4 protocols and both public surfaces.

---

## Phase 5: User Story 3 - Schema-Validated Structured Output (Priority: P2)

**Goal**: Support `ai.object` and `schema` on `generate`, `stream`, and `loop` via hidden tool call lowering, JSON text part conversion (or paired success result when mixed with normal tools in `loop`), and `AIError.partial` on decode/missing-tool failures.

**Independent Test**: Run `structured-output.test.ts` offline verifying Effect Schema, Standard Schema, and raw JSON Schema extraction across `ai.object`, `generate`, `stream`, and `loop` (standalone and alongside normal tools), plus `AIError.partial` with skipped peer tools on decode errors.

### Tests for User Story 3

- [X] T029 [P] [US3] Write offline integration tests for `ai.object` and `schema` on `generate`, `stream`, and `loop` (standalone conversion, mixed normal + hidden tools in `loop`, `AIError.partial` on decode failure or missing hidden tool call skipping peer tools) across both surfaces in `packages/ai/test/integration/structured-output.test.ts`

### Implementation for User Story 3

- [X] T030 [US3] Implement hidden structured-output tool synthesis (`schema` on `LLMRequest`/`RequestInput`), collision-safe tool injection, `toolChoice` resolution (forced when no normal tools, `"auto"`/step-1 choice in `loop` with normal tools), hidden-call JSON `TextPart` / paired success `ToolResultPart` conversion, `CollectedResult.object`, and `AIError.partial` failure handling per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) in `packages/ai/src/core/tool.ts` and `packages/ai/src/runtime/ai-service.ts`
- [X] T031 [US3] Implement `ai.object` and expose `schema` support across `generate`, `stream`, `loop`, and `collect` on both surfaces per `contracts/tools-loop-and-structured-api.md` in `packages/ai/src/runtime/ai-service.ts`, `packages/ai/src/runtime/promise-client.ts`, `packages/ai/src/index.ts`, and `packages/ai/src/effect.ts` (depends on T030)

**Checkpoint**: User Stories 1, 2, and 3 pass independently across all schema types and structured output modes.

---

## Phase 6: User Story 4 - Prompt Caching Wire Markers & Cache Usage Normalization (Priority: P2)

**Goal**: Translate `cache: "auto"`, `"none"`, granular `CachePolicy`, `ttl`, and manual `CacheHint`s into Anthropic `cache_control` breakpoints (strict 4-breakpoint cap with pre-flight error on >4 manual hints) and OpenAI `prompt_cache_retention`/`prompt_cache_options`, while normalizing cache token counts into `Usage`.

**Independent Test**: Run `caching.test.ts` offline using `compileRequest` and mock response fixtures across all 4 protocols asserting exact `cache_control` placement, >4 manual hint rejection, OpenAI `ttl` mapping, and `cacheReadInputTokens`/`cacheWriteInputTokens` values.

### Tests for User Story 4

- [X] T032 [P] [US4] Write unit tests for prompt caching (`cache: "auto"`, `"none"`, granular `CachePolicy`, `ttl`, manual `CacheHint`s, Anthropic 4-breakpoint cap & >4 manual hint fail-fast error, OpenAI `prompt_cache_retention: "24h"` vs `prompt_cache_options.ttl`, Gemini no-op, and `cacheReadInputTokens` / `cacheWriteInputTokens` normalization) in `packages/ai/test/unit/caching.test.ts`

### Implementation for User Story 4

- [X] T033 [US4] Implement Anthropic 4-breakpoint `cache_control` compiler (>4 manual `CacheHint` pre-flight `AIError` `invalid-request`, manual-first slot allocation across last tool, first system, distinct last system, and message boundary targets) and OpenAI `prompt_cache_retention` / `prompt_cache_options` mapper per `contracts/caching-and-wire-mapping.md` in `packages/ai/src/apis/shared/cache.ts`
- [X] T034 [US4] Integrate cache compilation and `Usage.cacheReadInputTokens` / `Usage.cacheWriteInputTokens` normalization per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/data-model.md) across `packages/ai/src/apis/messages.ts`, `packages/ai/src/apis/responses.ts`, `packages/ai/src/apis/chat-completions.ts`, and `packages/ai/src/apis/gemini.ts` (depends on T033)

**Checkpoint**: All 4 user stories are complete and independently verified offline.

---

## Phase 7: Polish & Cross-Cutting Concerns

**Purpose**: Final type-boundary verification, code hygiene, and end-to-end offline validation across the package.

- [X] T035 [P] Extend compile-time and `.d.ts` boundary checks for `tool`, `ai.loop`, `ai.collect`, `ai.object`, `@openagent/ai/apis`, and `@openagent/ai/providers` in `packages/ai/test/types/root-no-effect.test.ts`
- [X] T036 Run full [quickstart.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/quickstart.md) verification suite (`bun run typecheck`, `bun run build:types`, `bun run lint`, `bun test`) from repository root and confirm all gates pass offline

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: Starts immediately — updates `package.json` exports and scaffolds folders.
- **Foundational (Phase 2)**: Depends on Phase 1 — **BLOCKS** all user stories (`T003`–`T009`).
- **User Story 1 (Phase 3, P1)**: Depends on Phase 2 — delivers `@openagent/ai/apis` and `@openagent/ai/providers`.
- **User Story 2 (Phase 4, P1)**: Depends on Phase 2 (for core `tool()` / `ai.loop` / `ai.collect` on `TestLLM`) and `T026` integrates with US1 wire protocols.
- **User Story 3 (Phase 5, P2)**: Depends on Phase 4 (`tool` / `loop` / `schema-adapter` pipeline).
- **User Story 4 (Phase 6, P2)**: Depends on Phase 3 (wire protocol compilers & usage parsers); can run in parallel with Phase 4/5 once Phase 3 completes.
- **Polish (Phase 7)**: Depends on Phases 3–6 completion.

### Parallel Opportunities

- Within **Phase 2**: `T004`, `T005`, `T006`, and `T008` can run in parallel after Phase 1.
- Within **US1**: All 5 test files (`T010`–`T014`) can be authored in parallel; all 4 wire protocol modules (`T015`–`T018`) can be implemented in parallel; all 5 provider files (`T020`) can be written in parallel.
- Within **US2**: `T022`, `T023`, and `T024` tests can be authored in parallel.
- Within **US4**: `T032` and `T033` can start as soon as Phase 3 completes, independently of Phase 5 (`US3`).

---

## Parallel Example: User Story 1

```bash
# Write all protocol and provider tests in parallel:
Task: "T010 [P] [US1] packages/ai/test/unit/protocol-chat-completions.test.ts"
Task: "T011 [P] [US1] packages/ai/test/unit/protocol-responses.test.ts"
Task: "T012 [P] [US1] packages/ai/test/unit/protocol-messages.test.ts"
Task: "T013 [P] [US1] packages/ai/test/unit/protocol-gemini.test.ts"
Task: "T014 [P] [US1] packages/ai/test/integration/providers.test.ts"

# Implement all four wire protocols in parallel:
Task: "T015 [P] [US1] packages/ai/src/apis/chat-completions.ts"
Task: "T016 [P] [US1] packages/ai/src/apis/responses.ts"
Task: "T017 [P] [US1] packages/ai/src/apis/messages.ts"
Task: "T018 [P] [US1] packages/ai/src/apis/gemini.ts"
```

---

## Implementation Strategy

### MVP First (User Story 1 Only)

1. Complete Phase 1 (Setup) + Phase 2 (Foundational).
2. Complete Phase 3 (US1: 4 wire protocols + 5 core providers).
3. **STOP and VALIDATE**: Run protocol unit tests and `providers.test.ts` offline.

### Incremental Delivery

1. Setup + Foundational → Core streaming bridge, schema adapter, and SSE/error utilities ready.
2. US1 → Real wire protocols & providers (`@openagent/ai/apis`, `@openagent/ai/providers`).
3. US2 → Multi-step `tool()`, `ai.loop`, and `ai.collect` across both surfaces.
4. US3 → Structured output (`ai.object`, `schema`, `AIError.partial`).
5. US4 → Prompt caching wire markers (Anthropic 4-breakpoint cap, OpenAI `ttl`) & cache token usage normalization.
6. Polish → Type-boundary checks (`root-no-effect.test.ts`), `typecheck`, `lint`, and full `bun test`.

---

## Notes

- `[P]` tasks operate on independent files with no unmet dependencies.
- All tasks execute offline using deterministic fixtures (`compileRequest`, mock `fetch` SSE streams, `TestLLM`, duck-typed Standard Schema fixtures) — zero live API keys required.
- Strictly excludes compaction, freeform tools, WebSocket Responses transport, media modalities, additional providers beyond the 5 core providers, and Tauri/sidecar/React UI layers.
