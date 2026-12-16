> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.

# Feature Specification: Core @openagent/ai SDK Runtime & Testing Harness

**Feature Branch**: `001-core-ai-sdk`

**Created**: 2026-12-07

**Status**: Draft

**Input**: User description: "Implement Feature 01: Core `@openagent/ai` SDK runtime, schema contracts, provider/API builders, dual Promise + Effect surfaces, and deterministic testing harness based on `docs/TARGET_API.md`."

## Clarifications

### Session 2026-12-07

- Q: When downloading a third-party `Media.url` asset (not matching the provider origin and without explicit `asset.middleware`), should executor-wide middleware (e.g., `AI.make({ middleware })` / `RequestExecutor.middleware`) also be bypassed alongside call-scoped middleware? → A: Bypass only call-scoped middleware (`withMiddleware` / per-call `middleware`); executor-wide middleware still runs on all HTTP fetches.
- Q: How should `AIError.isRetryable` and typed `reason` errors map to the 12 `details.kind` variants defined in `docs/TARGET_API.md`? → A: Use `TARGET_API.md`'s 12 kebab-case `details.kind` values (`rate-limit`, `quota-exceeded`, `context-overflow`, `payload-too-large`, `invalid-reasoning`, `invalid-request`, `auth`, `content-filter`, `provider`, `timeout`, `network`, `unsupported`), with `isRetryable: true` for `rate-limit`, `provider`, `timeout`, and `network` (`false` for the remaining 8) and typed `reason` classes mapped into `details`.
- Q: Which package export entrypoints should Feature 01 expose for `RequestExecutor` and the testing/runtime surfaces? → A: Expose `@openagent/ai`, `@openagent/ai/effect`, `@openagent/ai/testing`, and `@openagent/ai/internal` (for `RequestExecutor`), keeping `@openagent/ai/apis` and `@openagent/ai/providers` out of scope for Feature 01.
- Q: Should `LLMRequest` and `ai.request(...)` include the `cache` field defaulting to `"auto"` (with `"none"` and granular policy opt-out) in Feature 01 while deferring provider caching markers (`cache_control` / `cachePoint`) to later slices? → A: Include `cache` on `LLMRequest` (defaulting to `"auto"` unless `"none"` or a granular `CachePolicy` is passed) in Feature 01, while deferring wire marker emission (`cache_control`, `cachePoint`) to provider slices.
- Q: How should an `AI.make({ fetch?, middleware? })` client behave when `dispose()` is called while requests are in flight or if new requests are made afterward? → A: `dispose()` is idempotent, aborts/interrupts any in-flight requests through the managed runtime, and causes any subsequent calls on that client to reject immediately with `AIError`.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Dual-Surface Text Request, Generation & Streaming (Priority: P1)

As a backend or application developer consuming `@openagent/ai`, I want to execute compiled requests, complete text/structured generations, and incremental response streams through either a standard async surface (`@openagent/ai`) or a composable typed-effect surface (`@openagent/ai/effect`), so that callers with or without Effect experience get identical runtime behavior, zero leaked internal runtime types on the standard surface, and clean resource disposal.

**Why this priority**: Dual-surface request execution and streaming form the primary runtime foundation that all higher-level agent orchestration, sidecar endpoints, and future providers depend on.

**Independent Test**: Can be fully tested offline by wiring an in-memory echo API into a runtime instance (`AI.make` for standard async callers and `AI.layer` / `AI.fetchLayer` / `AI.layerWith(executor)` for effectful callers) and verifying `request`, `text`, `generate`, `stream`, and `dispose` end-to-end.

**Acceptance Scenarios**:

1. **Given** a configured echo provider/model and a valid `LLMRequest`, **When** a caller invokes `ai.request`, `ai.text`, or `ai.generate` from `@openagent/ai`, **Then** the SDK returns plain Promises resolving to normalized response data without exposing any Effect types or requiring UI/desktop shell dependencies.
2. **Given** a streaming request via `ai.stream` on `@openagent/ai`, **When** the caller iterates with `for await...of`, **Then** incremental `StreamEvent` items arrive in order through completion (`Finish` and `Usage`) and aborting via `AbortSignal` terminates the stream cleanly without leaked handles.
3. **Given** an effectful caller importing `@openagent/ai/effect`, **When** it invokes `ai.request`, `ai.generate`, or `ai.stream` using `AI.layer`, `AI.fetchLayer`, or `AI.layerWith(executor)`, **Then** operations execute via the `AI` service and `RequestExecutor` with full typed error (`AIError`) and stream semantics.
4. **Given** an instance created with `AI.make({ fetch?, middleware? })`, **When** `dispose()` is called (once or repeatedly), **Then** `dispose()` is idempotent, interrupts any in-flight requests cleanly, and causes any subsequent requests on that client to reject immediately with a normalized `AIError`.

---

### User Story 2 - Data-Driven Provider/API Composition, Option Precedence & Fail-Fast Capability Checks (Priority: P1)

As an SDK author or integrator, I want to define providers and wire protocols declaratively using data-driven builders (`Provider.make`, `Provider.apiKey`, `Api.make`, `api.with`) and plain serializable model records with kind-gated accessors, so that unsupported capabilities fail fast before network I/O and per-call options override defaults in a strict, predictable order.

**Why this priority**: Declarative provider/model definitions, strict option layering, and pre-I/O capability validation prevent silent parameter drops and enforce core architectural invariants before any real provider integrations are added.

**Independent Test**: Can be tested independently by constructing provider/model definitions with `Provider.make` and `Api.make`/`api.with`, inspecting serialized model records, calling `compileRequest` with layered options, and invoking unsupported kind accessors (`image`, `video`, `speech`, `transcription`, `decision`, `embedding`) to verify immediate `UnsupportedOperation` rejection with zero network calls.

**Acceptance Scenarios**:

1. **Given** a wire API created via `Api.make(...)` and specialized via `api.with(...)`, **When** combined into a provider via `Provider.make(...)`, **Then** its model definitions are plain serializable records exposing kind-gated accessors (`model`, `image`, `video`, `speech`, `transcription`, `decision`, `embedding`).
2. **Given** a model record that does not support a requested modality or operation kind (e.g., calling `image` or `embedding` on a chat-only model), **When** that accessor or request is evaluated, **Then** it fails fast prior to network I/O with an `AIError` having `details.kind: "unsupported"` (backed by `UnsupportedOperation` reason) and `isRetryable: false`.
3. **Given** a request specifying portable generation options, `affinity` hints, model-typed `native` options, and `http` overlays (`headers`, `query`, `body`, `timeout`, `fetch`), **When** the request is compiled, **Then** options layer strictly in precedence order: portable knobs -> `affinity` -> `native` -> `http` overlays.

---

### User Story 3 - Credential Safety & Origin-Isolated Request Middleware (Priority: P2)

As a security-conscious system maintainer, I want API credentials to resolve lazily per request inside redacted `Secret` containers and request middleware to isolate provider-origin requests from third-party media downloads, so that secrets never leak into logs, serialized objects, or external CDN/presigned URL fetches.

**Why this priority**: Preventing credential leakage in logs, errors, and cross-origin asset downloads is a non-negotiable security boundary in the project constitution.

**Independent Test**: Can be tested independently with a mock `fetch` transport and `RequestExecutor` middleware that injects authorization headers, verifying header presence on provider-origin requests and complete header/middleware isolation when fetching third-party `Media.url` assets, alongside string/JSON/console redaction assertions on `Secret`.

**Acceptance Scenarios**:

1. **Given** a provider configured with `Provider.apiKey(...)` or `apiKey: false`, **When** a request is executed, **Then** credentials resolve lazily at request time (or are explicitly omitted when `apiKey: false`) and are wrapped in `Secret`.
2. **Given** a `Secret` instance, **When** inspected via `String(secret)`, `JSON.stringify(secret)`, or `console.log(secret)`, **Then** the raw secret value is redacted everywhere and is only accessible via explicit `Secret.value()`.
3. **Given** executor-wide and call-scoped middleware (`HttpMiddleware` in Effect, `FetchMiddleware` in Promise) attached to `RequestExecutor`, **When** the SDK fetches a provider-origin endpoint versus a third-party CDN or presigned `Media.url` asset, **Then** provider-origin downloads preserve both executor-wide and call-scoped middleware while third-party `Media.url` downloads bypass call-scoped middleware (unless explicitly attached via `Media.url(url, { middleware })`) and still run executor-wide middleware.

---

### User Story 4 - Canonical Message, Media Asset & Normalized Error Contracts (Priority: P2)

As a caller building multi-turn and multimodal workflows, I want schema-first contracts for requests, messages, media assets, usage/finish metadata, stream events, and normalized errors, so that inputs/outputs validate reliably at runtime and every failure maps cleanly to a structured, inspectable error taxonomy.

**Why this priority**: Canonical schemas and normalized error classification ensure uniform behavior across both public surfaces and prepare the contract layer for future provider adapters and sidecar HTTP/SSE boundaries.

**Independent Test**: Can be tested independently by validating schema round-trips for `LLMRequest`, `GenerationOptions`, `Message` (`user`, `assistant`, `tool`, `Message.text`, `Message.reasoning`, `Message.toolCalls`), `Media.Asset`/`Media.Source` variants (`bytes`, `base64`, `url`, `ref`, `file`, lazy decode/cache, `materialize`, `chunks`/`stream`), `StreamEvent`, `Usage`, `Finish`, and normalizing representative transport/provider failures into all 12 `AIError` `details.kind` variants.

**Acceptance Scenarios**:

1. **Given** messages constructed with `user`, `assistant`, and `tool` roles and helpers (`Message.text`, `Message.reasoning`, `Message.toolCalls`), **When** validated against canonical schemas, **Then** invalid payloads fail validation deterministically and valid structures serialize/deserialize cleanly.
2. **Given** a `Media.Asset` backed by `bytes`, `base64`, `url`, `ref`, or `file`, **When** accessed via `file`, `write`, `bytes`, `base64`, `dataUrl`, `chunks`/`stream`, or `materialize`, **Then** decoding/loading occurs lazily with caching and produces consistent byte/stream output.
3. **Given** any failure across validation, capability checks, transport, timeouts, cancellation, rate limiting, auth, or provider responses, **When** caught by callers, **Then** the failure is normalized to `AIError` with one of the 12 discriminated `details.kind` variants plus `isRetryable`, `status`, `code`, `retryAfterMs`, and `reason` metadata where applicable.

---

### User Story 5 - Offline Deterministic Testing Harness & End-to-End Echo Protocol (Priority: P3)

As a developer writing unit and integration tests for AI features, I want a deterministic offline testing module (`@openagent/ai/testing`) and an in-memory echo protocol, so that I can simulate queued responses, steady-state handlers, streaming failure/hang boundaries, request inspection, and concurrency gates without live provider keys or network access.

**Why this priority**: Deterministic fixture testing is required by the constitution to keep CI fast, reproducible, and free of live API dependencies.

**Independent Test**: Can be tested independently by importing `@openagent/ai/testing` (`TestLLM`, `TestAI`, `compileRequest`) and driving scripted success, error, mid-stream `failAfter`/`hangAfter`, `wait`, and `gate` scenarios against both `@openagent/ai` and `@openagent/ai/effect`.

**Acceptance Scenarios**:

1. **Given** `TestLLM` configured with `push`, `always`, or `serve`, **When** requests execute through `TestLLM.testLayer` or `TestAI.layer`/`TestAI.make`, **Then** callers receive scripted responses/streams deterministically and all captured requests are inspectable via `requests`.
2. **Given** a test verifying streaming resilience or concurrency, **When** configured with `failAfter`, `hangAfter`, `wait`, or `gate`, **Then** the stream fails or pauses at the exact scripted boundary and resumes/cancels deterministically under test control.
3. **Given** an in-memory/echo protocol built via `Api.make`, **When** executed through the full SDK pipeline (`compileRequest` -> `RequestExecutor` -> response/stream normalization), **Then** the entire end-to-end execution path is verified offline without real provider wire protocols.

---

### Edge Cases

- What happens when `compileRequest` receives conflicting keys across portable options, `affinity`, model `native` options, and `http` overlays (`headers`, `query`, `body`, `timeout`, `fetch`)? Higher-precedence layers must deterministically override lower-precedence ones in strict order (`portable -> affinity -> native -> http`).
- What happens when a `Secret`-wrapped API key is included in an error message, serialized request dump, or `console.log` output? It must always render as a redacted placeholder rather than exposing the underlying token.
- What happens when a provider has `apiKey: false` configured and no environment credential is set? Credential resolution must succeed without error and without injecting empty auth headers.
- What happens when a `Media.Asset` backed by a third-party presigned CDN `url` is materialized while both executor-wide and call-scoped auth middleware are active? The third-party fetch must bypass call-scoped middleware (unless explicitly attached via `Media.url(url, { middleware })`) while still executing executor-wide middleware; a provider-origin asset URL must retain the call's middleware.
- What happens when `dispose()` is called on an `AI.make(...)` client multiple times, during an active request, or before another call? Repeated `dispose()` calls are safe no-ops, active in-flight requests are aborted cleanly, and post-disposal calls reject immediately with `AIError`.
- What happens when `Media.ref(provider, id)` is passed to `bytes()` or `materialize()`? By design, provider file references cannot be downloaded locally and fail with a normalized `AIError`.
- What happens when `Media.Asset` decoding (`base64` -> `bytes` or `url` -> `materialize`) is requested multiple times? Lazy decode/fetch results must be cached cleanly without re-decoding or re-fetching unnecessarily, and corrupt/invalid payloads must yield a typed `AIError`.
- What happens when an `AbortSignal` aborts mid-stream or while a `TestLLM` `hangAfter`/`gate` is blocked? The stream and underlying fetch must abort promptly, perform `finally` cleanup, and surface a normalized non-retryable cancellation/abort error.
- What happens when an unsupported model kind accessor (e.g., `video`, `speech`, `transcription`, `decision`, `embedding`) is invoked or an unsupported option/modality is passed? Validation must fail fast with `AIError` (`details.kind: "unsupported"`, backed by `UnsupportedOperation` reason) before invoking `RequestExecutor` or `fetch`.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The package MUST live at `packages/ai` under package name `@openagent/ai`, using strict TypeScript (`strict: true`) and ESM-only module exports, with zero imports of React, DOM-only APIs, or Tauri/Rust bindings.
- **FR-002**: The package MUST expose four distinct entry points:
  - `@openagent/ai`: Standard Promise and `AsyncIterable` surface (`ai.request`, `ai.text`, `ai.generate`, `ai.stream`, `AI.make({ fetch?, middleware? })` with idempotent `dispose()` that cancels in-flight requests and rejects subsequent calls with `AIError`, and media asset helpers `file`, `write`, `bytes`, `base64`, `dataUrl`, `chunks`, `materialize`) with zero Effect types leaked in public signatures.
  - `@openagent/ai/effect`: Full Effect and Stream surface (`ai.request`, `ai.generate`, `ai.stream`, `AI.layer`, `AI.fetchLayer`, `AI.layerWith(executor)`, `Media`).
  - `@openagent/ai/internal`: Internal/advanced runtime utilities exposing `RequestExecutor` (`RequestExecutor.Service`, `RequestExecutor.middleware`, `RequestExecutor.withMiddleware`, `RequestExecutor.fetchLayer`).
  - `@openagent/ai/testing`: Deterministic test harness (`TestLLM`, `TestAI`, `compileRequest`).
- **FR-003**: Canonical contracts MUST be defined schema-first using Effect Schema for `LLMRequest` (rejecting inputs that supply both `prompt` and `messages`, and defaulting `cache` to `"auto"` unless `"none"` or a granular `CachePolicy` is supplied), `GenerationOptions`, `Message` (supporting `user`, `assistant`, and `tool` roles plus `Message.text`, `Message.reasoning`, and `Message.toolCalls` helpers), `Media.Asset` / `Media.Source`, `StreamEvent`, `Usage`, `Finish`, and `AIError`.
- **FR-004**: `Media.Asset` and `Media.Source` MUST support `bytes`, `base64`, `url`, `ref`, and `file` sources with lazy decoding and caching, `materialize`, and `chunks`/`stream` consumption, alongside the root asset helpers (`file`, `write`, `bytes`, `base64`, `dataUrl`, `chunks`, `materialize`). On `@openagent/ai`, `ai.file` and `ai.write` MUST lazy-load `node:fs/promises` without requiring an Effect `FileSystem` service, whereas on `@openagent/ai/effect`, `Media.file` and `Media.write` MUST use the Effect `FileSystem` service.
- **FR-005**: Every SDK failure MUST normalize to `AIError` containing one of the 12 discriminated `details.kind` variants (`rate-limit`, `quota-exceeded`, `context-overflow`, `payload-too-large`, `invalid-reasoning`, `invalid-request`, `auth`, `content-filter`, `provider`, `timeout`, `network`, `unsupported`), `isRetryable` (`true` for `rate-limit`, `provider`, `timeout`, and `network`; `false` for the remaining 8), top-level and `details` metadata fields (`status`, `code`, `retryAfterMs`), variant-scoped `details` fields (`parameter`, `timeoutMs`, `operation`), and typed `reason` mapping (`UnsupportedOperation`, `InvalidRequest`, `ContentPolicyError`, etc.).
- **FR-006**: `Secret` MUST support lazy credential resolution at request time (including `Provider.apiKey(...)` and `apiKey: false` opt-out), redact secret values in `String(...)`, `JSON.stringify(...)`, and `console.log(...)`, and expose the raw value only through `Secret.value()`.
- **FR-007**: `RequestExecutor` MUST support both executor-wide and call-scoped middleware (`HttpMiddleware` on the Effect surface and `FetchMiddleware` on the Promise surface) and MUST guarantee that call-scoped middleware is never applied to third-party CDN or presigned `Media.url` downloads (unless explicitly supplied on `Media.url(url, { middleware })`), while preserving both provider-origin download middleware and executor-wide middleware.
- **FR-008**: Request compilation MUST apply option precedence strictly in order: portable knobs -> `affinity` -> model-typed `native` -> `http` overlays (`headers`, `query`, `body`, `timeout`, `fetch`).
- **FR-009**: `Provider.make(...)`, `Provider.apiKey(...)`, `Api.make(...)`, and `api.with(...)` MUST compose providers and wire APIs data-driven, yielding plain serializable model records with kind-gated accessors (`model`, `image`, `video`, `speech`, `transcription`, `decision`, `embedding`).
- **FR-010**: Invoking an unsupported capability, modality, or kind-gated accessor MUST fail fast before any network I/O with `AIError` (`details.kind: "unsupported"` / `UnsupportedOperation` or `details.kind: "invalid-request"` / `InvalidRequest`), never silently dropping options or sending invalid requests.
- **FR-011**: `@openagent/ai/testing` MUST provide `TestLLM` (`testLayer`, `push`, `always`, `serve`, `requests`, `wait`, `gate`, response helpers, `failAfter`, `hangAfter`), `TestAI` (`layer`, `make`), and `compileRequest` for fully deterministic offline verification.
- **FR-012**: An in-memory/echo wire protocol built with `Api.make` MUST be included to exercise the end-to-end request compilation, `RequestExecutor` execution, streaming, and error-normalization pipeline without real provider wire protocols.
- **FR-013**: Real provider wire protocols and entrypoints (`@openagent/ai/apis`, `@openagent/ai/providers`, OpenAI, Anthropic, Gemini, etc.), tool execution loops (`ai.loop`, `tool()`), structured output (`ai.object`), provider-specific prompt caching wire markers (`cache_control`, `cachePoint`), compaction, media generation implementations beyond kind-gated fail-fast typing, and desktop shell/sidecar/React UI integration MUST remain out of scope for this feature slice.

### Key Entities *(include if feature involves data)*

- **LLMRequest & GenerationOptions**: Canonical request payload carrying normalized messages, optional system instructions, model reference, `cache` setting (defaulting to `"auto"`), portable generation knobs, `affinity`, model-typed `native` settings, and `http` overlays.
- **Message**: Discriminated conversation item (`user`, `assistant`, `tool`) composed of structured parts accessible via `Message.text`, `Message.reasoning`, and `Message.toolCalls`.
- **Media.Asset & Media.Source**: Lazy multimodal payload descriptor supporting `bytes`, `base64`, `url`, `ref`, and `file` inputs with cached decoding, byte/chunk streaming, and origin awareness for middleware isolation.
- **StreamEvent, Usage & Finish**: Canonical incremental streaming event union, token/cost accounting record, and terminal completion reason/metadata.
- **AIError**: Normalized, serializable error representation carrying a 12-variant discriminated `details.kind` payload (`rate-limit`, `quota-exceeded`, `context-overflow`, `payload-too-large`, `invalid-reasoning`, `invalid-request`, `auth`, `content-filter`, `provider`, `timeout`, `network`, `unsupported`), `isRetryable` flag (`true` for transient kinds), mapped `reason` error, and optional `status`, `code`, `retryAfterMs`, `parameter`, `timeoutMs`, and `operation` fields.
- **Secret**: Redacted credential wrapper resolving lazily at request execution time with explicit `Secret.value()` boundary access.
- **Provider, Api & Model Record**: Data-driven definitions (`Provider.make`, `Api.make`, `api.with`) producing plain serializable model records and kind-gated capability accessors.
- **RequestExecutor & Middleware**: Transport execution boundary applying executor-wide and call-scoped middleware (`HttpMiddleware` / `FetchMiddleware`) with origin-based credential isolation.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of public operations on the standard async surface expose plain asynchronous promises and iterables with zero internal effect-runtime types visible in consumer-facing signatures.
- **SC-002**: 100% of unsupported model kinds, modalities, or invalid requests fail fast prior to invoking transport dispatch, resulting in zero outbound network requests for invalid calls.
- **SC-003**: 100% of credential values remain redacted across string formatting, JSON serialization, logging, and error outputs, and 0 credential headers leak to third-party media downloads while 100% of provider-origin downloads preserve configured middleware.
- **SC-004**: 100% of layered option combinations resolve deterministically in the exact four-stage precedence order (`portable -> affinity -> native -> http`).
- **SC-005**: All 12 failure categories normalize consistently across both runtime surfaces with accurate retryability classification and preserved status/code/retry metadata.
- **SC-006**: 100% of core request compilation, streaming, media loading, middleware isolation, and error-normalization scenarios execute deterministically offline with zero live provider credentials required.
- **SC-007**: The core SDK package builds and passes strict static checks and unit verification with zero dependencies on UI presentation layers, browser-only globals, or native desktop shell modules.

## Assumptions

- **Reference Document**: Requirements and public API shapes are aligned with [TARGET_API.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/docs/TARGET_API.md) and the project constitution ([constitution.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/.specify/memory/constitution.md)).
- **Workspace Initialization**: Because the repository currently contains only `.specify/` and `.agents/`, Feature 01 includes establishing the initial workspace package configuration needed for `packages/ai` (`@openagent/ai`) on Bun + strict ESM TypeScript.
- **Scope Boundaries**:
  - **In Scope**: `packages/ai` scaffold, Effect Schema contracts, `Secret`, `RequestExecutor` (`@openagent/ai/internal`) + origin-isolated middleware, option precedence layering, `Provider.make`/`Provider.apiKey`/`Api.make`/`api.with`, serializable model records with kind-gated `details.kind: "unsupported"` (`UnsupportedOperation`) fail-fast behavior, dual `@openagent/ai` and `@openagent/ai/effect` surfaces, `@openagent/ai/testing` deterministic harness, and an in-memory/echo `Api.make` test protocol.
  - **Out of Scope**: Real provider wire protocols and entrypoints (`@openagent/ai/apis`, `@openagent/ai/providers`, OpenAI, Anthropic, Gemini, etc.), tool loops (`ai.loop`, `tool()`), structured output (`ai.object`), provider-specific prompt caching wire markers, compaction, media generation implementations (`image`, `video`, `speech`, `transcription`, `decision`, `embedding`), Tauri shell, Bun sidecar HTTP/SSE server, and React frontend.
