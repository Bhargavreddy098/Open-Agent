---

description: "Actionable, dependency-ordered task list for Core @openagent/ai SDK Runtime & Testing Harness"
---

# Tasks: Core `@openagent/ai` SDK Runtime & Testing Harness

**Input**: Design documents from `/specs/001-core-ai-sdk/`
**Prerequisites**: `plan.md` (required), `spec.md` (required), `research.md`, `data-model.md`, `contracts/`, `quickstart.md`

**Tests**: Deterministic offline test tasks (unit, integration, and compile-time type-boundary tests) are explicitly included per [constitution.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/.specify/memory/constitution.md) Principle VI, [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/spec.md), and [plan.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/plan.md).

**Organization**: Tasks are grouped by user story (`US1`–`US5`) to enable independent implementation and testing of each slice.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: User story label (`[US1]`–`[US5]`) for user story phases only
- Every task includes exact target file paths and explicit [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) `Entity.field` citations where constrained fields are implemented.

## Path Conventions

- Monorepo workspace root: `package.json`, `tsconfig.base.json`
- SDK package: `packages/ai/package.json`, `packages/ai/tsconfig.json`, `packages/ai/src/`, `packages/ai/test/`

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Initialize the Bun workspace monorepo and strict ESM TypeScript package scaffold for `@openagent/ai`.

- [X] T001 Create Bun workspace root configuration (`"workspaces": ["packages/*"]`, `typecheck`, `lint`, and `test` scripts) in `package.json`
- [X] T002 [P] Create shared strict ESM TypeScript configuration (`strict: true`, `noUncheckedIndexedAccess: true`, `exactOptionalPropertyTypes: true`, `moduleResolution: "bundler"`, zero DOM/React libs) in `tsconfig.base.json`
- [X] T003 [P] Create `@openagent/ai` package manifest (`"type": "module"`, subpath exports `.`, `./effect`, `./internal`, `./testing`, and `effect` / `@effect/platform` / `@effect/platform-node` dependencies) in `packages/ai/package.json`
- [X] T004 [P] Create package TypeScript configuration extending `../../tsconfig.base.json` in `packages/ai/tsconfig.json`
- [X] T005 Install workspace dependencies with `bun install` and create directory layout (`packages/ai/src/{core,registry,runtime,testing}`, `packages/ai/test/{unit,integration,types}`)
- [X] T006 [P] Configure lint and static conformance script enforcing ESM-only, zero `any`, zero `var`/`require`, zero silent `catch {}`, and zero React/DOM/Tauri imports in `package.json` and `packages/ai/package.json`

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Core schema contracts, redacted credentials, base transport executor, and service skeletons required before any user story can execute end-to-end.

**⚠️ CRITICAL**: No user story phase can complete until this foundation is in place.

- [X] T007 Implement `AIError` and typed reason classes (`UnsupportedOperation`, `InvalidRequest`, `ContentPolicyError`) covering all 12 discriminated variants per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`AIError.details`, `AIError.isRetryable`, `AIError.status`, `AIError.code`, `AIError.retryAfterMs`, `AIError.message`, `AIError.reason`) in `packages/ai/src/core/errors.ts`
- [X] T008 [P] Implement `Secret` opaque redacted wrapper (`String`, `JSON.stringify`, `util.inspect`, `Secret.value`) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`Secret`) in `packages/ai/src/core/secret.ts`
- [X] T009 [P] Implement Effect Schemas for portable knobs, HTTP overlays, timeouts, and caching per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`GenerationOptions.maxTokens`, `GenerationOptions.temperature`, `GenerationOptions.topP`, `GenerationOptions.topK`, `GenerationOptions.frequencyPenalty`, `GenerationOptions.presencePenalty`, `GenerationOptions.seed`, `GenerationOptions.stop`, `HttpOptions.headers`, `HttpOptions.query`, `HttpOptions.body`, `HttpOptions.timeout`, `HttpOptions.fetch`, `HttpOptions.encoding`, `HttpOptions.tls`, `HttpTimeout`, `CachePolicy`, `CacheSetting`, `CacheHint`) in `packages/ai/src/core/options.ts`
- [X] T010 [P] Implement core `Media.Source` and `Media.Asset` Effect Schemas and constructors (`bytes`, `base64`, `url`, `ref`, `file`, `fromDataUrl`, lazy cache state) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`Media.Source`, `Media.Asset.source`, `Media.Asset.mediaType`, `Media.Asset.middleware`, `Media.Asset.origin`) in `packages/ai/src/core/media.ts`
- [X] T011 Implement `Message` and content part Effect Schemas and inspection helpers (`Message.user`, `Message.assistant`, `Message.tool`, `Message.text`, `Message.reasoning`, `Message.toolCalls`) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`UserMessage.role`, `UserMessage.content`, `AssistantMessage.role`, `AssistantMessage.content`, `AssistantMessage.native`, `ToolMessage.role`, `ToolMessage.content`, `TextPart.type`, `ReasoningPart.type`, `MediaPart.type`, `ToolCallPart.type`, `ToolResultPart.type`) in `packages/ai/src/core/message.ts` (depends on T009, T010)
- [X] T012 Implement `StreamEvent`, `Usage`, `FinishReason`, `Finish`, and `GenerationResponse` Effect Schemas per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`StreamEvent.type`, `Usage.inputTokens`, `Usage.outputTokens`, `Usage.totalTokens`, `Usage.reasoningTokens`, `Usage.cacheReadInputTokens`, `Usage.cacheWriteInputTokens`, `Usage.contextTokens`, `Usage.cost`, `Usage.native`, `FinishReason`, `Finish.reason`, `Finish.detail`, `Finish.raw`, `Finish.native`, `GenerationResponse.message`, `GenerationResponse.usage`, `GenerationResponse.finish`) in `packages/ai/src/core/stream-event.ts` (depends on T010, T011; runs in parallel with T013 once T011 completes)
- [X] T013 Implement `LLMRequest` Effect Schema, `prompt` vs `messages` exclusivity check, and `cache: "auto"` default normalization per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`LLMRequest.model`, `LLMRequest.system`, `LLMRequest.messages`, `LLMRequest.cache`, `LLMRequest.affinity`, `LLMRequest.native`, `LLMRequest.http`, `LLMRequest.includeRaw`) in `packages/ai/src/core/request.ts` (depends on T007, T009, T011)
- [X] T014 Implement base `ApiDefinition` and `ModelRecord` types and `Api.make` / `Provider.make` foundational builders per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`ApiDefinition.name`, `ApiDefinition.kind`, `ApiDefinition.baseURL`, `ApiDefinition.metadataKey`, `ApiDefinition.auth`, `ApiDefinition.query`, `ApiDefinition.options`, `ApiDefinition.compatibility`, `ApiDefinition.capabilities`, `ApiDefinition.stream`, `ModelRecord.kind`, `ModelRecord.id`, `ModelRecord.provider`, `ModelRecord.api`, `ModelRecord.auth`, `ModelRecord.apiKey`, `ModelRecord.baseURL`, `ModelRecord.headers`, `ModelRecord.body`, `ModelRecord.native`, `ProviderAuth.type`) in `packages/ai/src/registry/api.ts` and `packages/ai/src/registry/provider.ts` (depends on T007, T008, T012, T013)
- [X] T015 Implement `RequestExecutor` service (`Service`, `fetchLayer`, `makeLayer`, `middleware`, `withMiddleware`, `withStreamMiddleware`) around `@effect/platform` `HttpClient` and `globalThis.fetch` per `contracts/internal-executor-api.md` in `packages/ai/src/runtime/executor.ts` (depends on T007, T009)

**Checkpoint**: Foundation ready — user story slices can now be built and validated independently.

---

## Phase 3: User Story 1 - Dual-Surface Text Request, Generation & Streaming (Priority: P1) 🎯 MVP

**Goal**: Deliver working `ai.request`, `ai.text`, `ai.generate`, `ai.stream`, `AI.layer` / `AI.fetchLayer` / `AI.layerWith`, and `AI.make({ fetch?, middleware? })` with idempotent `dispose()` across `@openagent/ai`, `@openagent/ai/effect`, and `@openagent/ai/internal`, proven offline with an in-memory echo `Api.make` protocol.

**Independent Test**: Wire the echo `Api.make` protocol into both `AI.make({ fetch })` and `AI.fetchLayer` / `AI.layerWith(executor)` and verify `request`, `text`, `generate`, `stream`, `AbortSignal` cancellation, `dispose()`, and zero Effect type leakage on `@openagent/ai`.

### Tests for User Story 1

> **NOTE: Write these tests FIRST and verify they fail before implementation completes.**

- [X] T016 [P] [US1] Write compile-time type-boundary test verifying zero Effect types (`Effect`, `Stream`, `Layer`, `Context`, `Cause`, `Exit`, `Scope`) leak from `@openagent/ai` root exports in `packages/ai/test/types/root-no-effect.test.ts`
- [X] T017 [P] [US1] Write offline integration test for echo pipeline across `@openagent/ai` and `@openagent/ai/effect` (`request`, `text`, `generate`, `stream`, `AI.layer` with `Layer.provideMerge`, `AI.fetchLayer`, `AI.layerWith`; importing `echo-api` directly from `packages/ai/src/testing/echo-api.ts`) in `packages/ai/test/integration/echo-pipeline.test.ts`
- [X] T018 [P] [US1] Write integration test for `AI.make({ fetch?, middleware? })` lifecycle (`dispose()` idempotency, in-flight `AbortSignal`/fiber interruption, post-disposal `AIError` rejection) in `packages/ai/test/integration/promise-client.test.ts`

### Implementation for User Story 1

- [X] T019 [P] [US1] Implement `AI.Service`, `AI.layer` (requiring `RequestExecutor.Service` for `Layer.provideMerge`), `AI.fetchLayer`, `AI.layerWith`, and top-level `ai.request`/`ai.generate`/`ai.stream` delegation per `contracts/effect-api.md` in `packages/ai/src/runtime/ai-service.ts`
- [X] T020 [P] [US1] Implement in-memory/echo `Api.make` test protocol (`createEchoApi` / `echoProvider`) exercising `RequestExecutor` streaming and `GenerationResponse` assembly per `contracts/testing-api.md` in `packages/ai/src/testing/echo-api.ts`
- [X] T021 [US1] Implement `AI.make({ fetch?, middleware? })`, default `ai` client, `ManagedRuntime` isolation, `async`/`await` + `AsyncIterable` stream bridge with `try`/`catch`/`finally` + `AbortSignal` cleanup, and idempotent `dispose()` per `contracts/root-promise-api.md` in `packages/ai/src/runtime/promise-client.ts` (depends on T019)
- [X] T022 [P] [US1] Export `@openagent/ai/internal` entrypoint (`RequestExecutor`) per `contracts/internal-executor-api.md` in `packages/ai/src/internal.ts`
- [X] T023 [P] [US1] Export `@openagent/ai/effect` entrypoint (`ai`, `AI`, `Media`, `Message`, `LLMRequest`, `GenerationOptions`, `StreamEvent`, `Usage`, `Finish`, `AIError`, reason classes, `Secret`, `Provider`, `Api`) per `contracts/effect-api.md` in `packages/ai/src/effect.ts` (depends on T019)
- [X] T024 [US1] Export `@openagent/ai` Promise root entrypoint with zero Effect types leaked in public signatures per `contracts/root-promise-api.md` in `packages/ai/src/index.ts` (depends on T021)

**Checkpoint**: User Story 1 (MVP) is complete and passes `echo-pipeline.test.ts`, `promise-client.test.ts`, and `root-no-effect.test.ts`.

---

## Phase 4: User Story 2 - Data-Driven Provider/API Composition, Option Precedence & Fail-Fast Capability Checks (Priority: P1)

**Goal**: Deliver full `Provider.make`, `Provider.apiKey`, `Api.make`, `api.with`, plain serializable model records with kind-gated accessors, 4-stage option precedence (`portable -> affinity -> native -> http`), and pre-I/O fail-fast capability validation (`UnsupportedOperation` / `InvalidRequest`).

**Independent Test**: Construct custom providers and specialized APIs via `Provider.make` and `Api.make`/`api.with`, inspect serialized model records, run `compileRequest` to verify 4-stage option override order, and invoke unsupported kinds/options to verify immediate `UnsupportedOperation` / `InvalidRequest` rejection with zero network calls.

### Tests for User Story 2

- [X] T025 [P] [US2] Write compile-time type test verifying kind-gated provider accessors (`model`, `image`, `video`, `speech`, `transcription`, `decision`, `embedding`) omit unconfigured kinds and type `native` options per model in `packages/ai/test/types/provider-kinds.test.ts`
- [X] T026 [P] [US2] Write unit test for 4-stage option precedence (`portable -> affinity -> native -> http`), `cache: "auto"` default/`"none"` opt-out, and `prompt`+`messages` rejection in `packages/ai/test/unit/options-compile.test.ts`
- [X] T027 [P] [US2] Write unit test for `Provider.make`, `Api.make`, `api.with`, plain serializable model spread, `requireBaseURL: true`, and pre-I/O `UnsupportedOperation` failure on unsupported model kinds/APIs in `packages/ai/test/unit/provider-api.test.ts`

### Implementation for User Story 2

- [X] T028 [US2] Implement `api.with(...)` immutable copy specialization and API kind/capability metadata handling per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`ApiDefinition.baseURL`, `ApiDefinition.metadataKey`, `ApiDefinition.query`, `ApiDefinition.auth`, `ApiDefinition.options`, `ApiDefinition.compatibility`, `ApiDefinition.capabilities`) in `packages/ai/src/registry/api.ts`
- [X] T029 [US2] Implement `Provider.apiKey(...)` descriptor and kind-gated `Provider.make` accessors (`model`, `image`, `video`, `speech`, `transcription`, `decision`, `embedding`) returning plain serializable `ModelRecord`s and failing fast with `UnsupportedOperation` on unsupported kinds/APIs per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`ProviderAuth.env`, `ProviderAuth.header`, `ProviderAuth.prefix`, `ProviderAuth.authToken`, `ModelRecord.kind`) in `packages/ai/src/registry/provider.ts`
- [X] T030 [US2] Implement 4-stage option precedence layering (`portable -> affinity -> native -> http`) and pure `compileRequest` pipeline with pre-I/O modality/kind/baseURL validation (`UnsupportedOperation` / `InvalidRequest`) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`LLMRequest.affinity`, `LLMRequest.native`, `LLMRequest.http`, `HttpOptions.headers`, `HttpOptions.query`, `HttpOptions.body`, `HttpOptions.timeout`, `HttpOptions.fetch`) in `packages/ai/src/core/options.ts` and `packages/ai/src/core/request.ts`
- [X] T031 [US2] Wire pre-I/O validation and compiled request dispatch into `AI.Service` (including kind-gated `UnsupportedOperation` stubs for `image`, `video`, `speech`, `transcription`, `decision`, `embedding` namespaces) in `packages/ai/src/runtime/ai-service.ts` (depends on T029, T030)

**Checkpoint**: User Story 2 is complete; `compileRequest`, provider/API builders, and kind-gated fail-fast checks pass independently.

---

## Phase 5: User Story 3 - Credential Safety & Origin-Isolated Request Middleware (Priority: P2)

**Goal**: Enforce lazy request-time `Secret` credential resolution (`Provider.apiKey`, `apiKey: false`, request override) with universal redaction, and isolate call-scoped middleware from third-party CDN/presigned `Media.url` fetches while preserving executor-wide and provider-origin middleware.

**Independent Test**: Run mock `fetch` assertions verifying `Secret` redaction across `String`/`JSON.stringify`/`console.log`, lazy env lookup, `apiKey: false` header omission, and header presence/absence across provider-origin vs third-party `Media.url` downloads under active executor-wide and call-scoped middleware.

### Tests for User Story 3

- [X] T032 [P] [US3] Write unit test verifying `Secret` redaction (`String`, `JSON.stringify`, `console.log`, error dumps), `Secret.value()`, lazy request-time env resolution, request `apiKey` override, and `apiKey: false` in `packages/ai/test/unit/secret.test.ts`
- [X] T033 [P] [US3] Write unit test verifying `RequestExecutor` middleware origin isolation: call-scoped middleware applies to provider requests and same-origin result `Media.url` assets, bypasses third-party CDN/presigned `Media.url` downloads, honors explicit `Media.url(url, { middleware })`, and preserves executor-wide middleware in `packages/ai/test/unit/executor-middleware.test.ts`

### Implementation for User Story 3

- [X] T034 [US3] Implement lazy request-time credential resolution (`Provider.apiKey` env fallback list, `authToken` mode, request-level `apiKey` override, and `apiKey: false` bypass) wrapped in `Secret` inside request compilation in `packages/ai/src/core/secret.ts` and `packages/ai/src/core/request.ts`
- [X] T035 [US3] Implement `FiberRef`-backed call-scoped middleware tracking, provider origin capture (`asset.origin`, `asset.middleware`), and origin-isolated download routing in `RequestExecutor` and `Media.Asset` per `contracts/internal-executor-api.md` in `packages/ai/src/runtime/executor.ts` and `packages/ai/src/core/media.ts`
- [X] T036 [US3] Wire per-call `{ middleware }` `FetchMiddleware` adapter and `Media.url(..., { middleware })` handling on the Promise surface per `contracts/root-promise-api.md` in `packages/ai/src/runtime/promise-client.ts` (depends on T035)

**Checkpoint**: User Story 3 is complete; credential safety and origin-isolated middleware tests pass offline.

---

## Phase 6: User Story 4 - Canonical Message, Media Asset & Normalized Error Contracts (Priority: P2)

**Goal**: Complete all `Media.Asset` source variants (`bytes`, `base64`, `url`, `ref`, `file`), lazy cached decoding/materialization/chunk streaming, surface-specific file I/O (`node:fs/promises` on `@openagent/ai` vs Effect `FileSystem` on `@openagent/ai/effect`), and full 12-kind `AIError` transport/HTTP/timeout/abort normalization.

**Independent Test**: Validate round-trip schemas for `Message`, `Media.Asset`, `StreamEvent`, `Usage`, and `Finish`; test lazy decode caching, `ai.file`/`ai.write` vs `Media.file`/`Media.write`, `Media.ref` rejection, and normalization of all 12 `AIError.details.kind` variants across both surfaces.

### Tests for User Story 4

- [X] T037 [P] [US4] Write unit test covering all 12 `AIError.details.kind` variants (`rate-limit`, `quota-exceeded`, `context-overflow`, `payload-too-large`, `invalid-reasoning`, `invalid-request`, `auth`, `content-filter`, `provider`, `timeout`, `network`, `unsupported`), `isRetryable`, `status`/`code`/`retryAfterMs`/`parameter`/`timeoutMs`/`operation`, and typed `reason` mapping in `packages/ai/test/unit/errors.test.ts`
- [X] T038 [P] [US4] Write unit test covering `Media.Asset` (`bytes`, `base64`, `url`, `ref`, `file`, `fromDataUrl`, magic-byte sniffing, single-flight lazy decode/fetch cache, `chunks`/`stream`, `materialize`, `ai.file`/`ai.write` lazy `node:fs/promises`, and `Media.file`/`Media.write` with `NodeFileSystem.layer`) in `packages/ai/test/unit/media.test.ts`

### Implementation for User Story 4

- [X] T039 [US4] Complete `Media.Asset` lazy single-flight decode/fetch cache, magic-byte MIME sniffing, `chunks`/`stream`, `materialize`, `Media.ref` `UnsupportedOperation` rejection, and Effect `FileSystem` `Media.file` / `Media.write` in `packages/ai/src/core/media.ts`
- [X] T040 [US4] Implement lazy `node:fs/promises` `ai.file` / `ai.write` and root asset helpers (`bytes`, `base64`, `dataUrl`, `chunks`, `materialize`) with `try`/`catch`/`finally` `AIError` normalization on `@openagent/ai` in `packages/ai/src/runtime/promise-client.ts` (depends on T039)
- [X] T041 [US4] Complete HTTP status, `retry-after`, `total`/`headers`/`chunk` timeout, network error, and `AbortSignal` normalization into all 12 `AIError.details.kind` variants across `RequestExecutor` and Promise facade in `packages/ai/src/core/errors.ts`, `packages/ai/src/runtime/executor.ts`, and `packages/ai/src/runtime/promise-client.ts`

**Checkpoint**: User Story 4 is complete; all media asset sources, file helpers, and 12 `AIError` variants pass independently.

---

## Phase 7: User Story 5 - Offline Deterministic Testing Harness & End-to-End Echo Protocol (Priority: P3)

**Goal**: Deliver the full `@openagent/ai/testing` harness (`TestLLM`, `TestAI`, and `compileRequest` export) for offline deterministic verification of queues, fallbacks, request recording, arrival waits, scoped concurrency gates, and mid-stream failure/hang boundaries.

**Independent Test**: Import `@openagent/ai/testing` and exercise `TestLLM.testLayer` (`push`, `always`, `serve`, `requests`, `wait`, `gate`, `text`, `textWithUsage`, `toolCall`, `stop`, `toolCalls`, `complete`, `failAfter`, `hangAfter`, exhausted-queue defect, media unimplemented failure), `TestAI` (`layer`, `make`), and `compileRequest`.

### Tests for User Story 5

- [X] T042 [P] [US5] Write integration test verifying `TestLLM` (`push` FIFO, `always`/`serve` replacement, `requests` + `transformRequest`, concurrent `wait`, scoped `gate` auto-release, `failAfter`, `hangAfter`, exhausted queue defect, media rejection), `TestAI` (`layer`, `make`), and `compileRequest` in `packages/ai/test/integration/test-harness.test.ts`

### Implementation for User Story 5

- [X] T043 [P] [US5] Implement `TestLLM` (`Test`, `testLayer`, `push`, `always`, `serve`, `requests`, `wait`, `gate`, response helpers, `failAfter`, `hangAfter`) managing [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) (`TestLLM` state: `queue`, `fallback`, `recorded`, `waiters`, `gates`) per `contracts/testing-api.md` in `packages/ai/src/testing/test-llm.ts`
- [X] T044 [P] [US5] Implement `TestAI` (`layer`, `make`) defecting with `"AI.<operation> is not implemented in this test"` for unstubbed operations per `contracts/testing-api.md` in `packages/ai/src/testing/test-ai.ts`
- [X] T045 [US5] Export `@openagent/ai/testing` entrypoint (`TestLLM`, `TestAI`, `compileRequest`, and echo test protocol helpers) per `contracts/testing-api.md` in `packages/ai/src/testing.ts` (depends on T020, T030, T043, T044)

**Checkpoint**: All 5 user stories are implemented and independently testable offline.

---

## Phase 8: Polish & Cross-Cutting Concerns

**Purpose**: Final static quality gates, constitutional compliance verification, and end-to-end validation across all packages and subpaths.

- [X] T046 [P] Audit `packages/ai/src` and `packages/ai/test` for Constitution Principle III & I compliance (ESM-only, zero `any`, zero `var`/`require`, zero silent `catch {}`, `async`/`await` + `try`/`catch`/`finally` outside Effect internals, zero `@opencode/ai` naming, zero React/DOM/Tauri imports)
- [X] T047 Run full `quickstart.md` validation suite (`bun run typecheck`, `bun run lint`, `bun test`) from repository root and confirm zero warnings/errors

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: No dependencies — start immediately.
- **Foundational (Phase 2)**: Depends on Setup (Phase 1) — BLOCKS all user stories (`US1`–`US5`).
- **User Story 1 (Phase 3, P1 — MVP)**: Depends on Foundational (Phase 2).
- **User Story 2 (Phase 4, P1)**: Depends on Foundational (Phase 2); extends `registry/` and `core/` contracts.
- **User Story 3 (Phase 5, P2)**: Depends on Foundational (Phase 2) and integrates with `RequestExecutor` / `promise-client.ts` from US1 (`T021`).
- **User Story 4 (Phase 6, P2)**: Depends on Foundational (Phase 2) and completes `Media` / `AIError` handling across `core/`, `runtime/executor.ts`, and `runtime/promise-client.ts`.
- **User Story 5 (Phase 7, P3)**: Depends on Foundational (Phase 2) and `compileRequest` (`T030` in US2) + `AI.Service` (`T019` in US1).
- **Polish (Phase 8)**: Depends on all desired user stories (`Phase 3`–`Phase 7`) being complete.

### User Story Dependency Graph

```text
Phase 1 (Setup)
  └── Phase 2 (Foundational)
        ├── Phase 3: US1 (P1 MVP — Dual Surfaces + Echo Pipeline)
        │     ├── Phase 5: US3 (P2 — Secret & Origin-Isolated Middleware)
        │     └── Phase 6: US4 (P2 — Media FS/Cache & 12-Kind AIError)
        └── Phase 4: US2 (P1 — Provider/Api Builders, 4-Stage Precedence, Fail-Fast)
              └── Phase 7: US5 (P3 — TestLLM, TestAI, compileRequest)
                    └── Phase 8: Polish & Full Gate Verification
```

### Parallel Opportunities

- **Phase 1**: `T002`, `T003`, `T004`, `T006` run in parallel after `T001`.
- **Phase 2**: `T008`, `T009`, `T010` run in parallel; `T012` runs in parallel with `T013` once `T011` completes.
- **Phase 3 (US1)**: `T016`, `T017`, `T018` (tests) run in parallel; `T019`, `T020`, `T022` run in parallel.
- **Phase 4 (US2)**: `T025`, `T026`, `T027` (tests) run in parallel.
- **Phase 5 (US3)**: `T032`, `T033` (tests) run in parallel.
- **Phase 6 (US4)**: `T037`, `T038` (tests) run in parallel.
- **Phase 7 (US5)**: `T043`, `T044` run in parallel alongside `T042`.

---

## Parallel Example: User Story 1

```text
# Launch US1 test tasks together first:
T016 [P] [US1] packages/ai/test/types/root-no-effect.test.ts
T017 [P] [US1] packages/ai/test/integration/echo-pipeline.test.ts
T018 [P] [US1] packages/ai/test/integration/promise-client.test.ts

# Launch independent US1 implementation modules together:
T019 [P] [US1] packages/ai/src/runtime/ai-service.ts
T020 [P] [US1] packages/ai/src/testing/echo-api.ts
T022 [P] [US1] packages/ai/src/internal.ts
```

---

## Implementation Strategy

### MVP First (User Story 1 Only)

1. Complete Phase 1: Setup (`T001`–`T006`).
2. Complete Phase 2: Foundational (`T007`–`T015`).
3. Complete Phase 3: User Story 1 (`T016`–`T024`).
4. **STOP and VALIDATE**: Run `bun run typecheck` and `bun test packages/ai/test/types/root-no-effect.test.ts packages/ai/test/integration/echo-pipeline.test.ts packages/ai/test/integration/promise-client.test.ts`.

### Incremental Delivery

1. Setup + Foundational → Core schemas & base executor ready.
2. Add US1 (`P1`) → Dual-surface Promise + Effect runtime & Echo protocol verified (MVP!).
3. Add US2 (`P1`) → Full `Provider.make`/`Api.make`/`api.with`, 4-stage option precedence, and fail-fast capability checks verified.
4. Add US3 (`P2`) → Lazy `Secret` resolution/redaction and origin-isolated middleware verified.
5. Add US4 (`P2`) → Full `Media.Asset` lazy cache/FS bridges and 12-kind `AIError` normalization verified.
6. Add US5 (`P3`) → Full `@openagent/ai/testing` harness (`TestLLM`, `TestAI`, `compileRequest`) verified.
7. Polish (`Phase 8`) → Full repo `typecheck`, `lint`, and `bun test` green.

---

## Notes

- Every task follows `- [ ] T### [P?] [USx?] Description with path` formatting.
- All constrained entities and fields from [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) are explicitly cited in their implementing tasks.
- Avoid writing code outside the active vertical slice (`@openagent/ai/apis`, `@openagent/ai/providers`, `ai.loop`, `ai.object`, caching wire markers, compaction, Tauri, sidecar, and React remain deferred).
