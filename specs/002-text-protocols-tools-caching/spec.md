> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.

# Feature Specification: Core Text Wire Protocols, Tool Loops, Structured Output, and Prompt Caching

**Feature Branch**: `002-text-protocols-tools-caching`

**Created**: 2026-12-08

**Status**: Draft

**Input**: User description: "Implement Feature 02: Core Text Wire Protocols, Tool Loops, Structured Output, and Prompt Caching for `@openagent/ai` following `docs/TARGET_API.md` and `.specify/memory/constitution.md`."


## Clarifications

### Session 2026-12-08

- Q: Should request inputs accept `tools` strictly as an ordered array, or accept both an ordered array and a named dictionary object? → A: Accept either an ordered array (`tools: [...]`) or a dictionary object (`tools: { myTool }`), normalizing dictionaries into an ordered array in insertion order and rejecting duplicate or mismatched names before sending.
- Q: How should the Anthropic `Messages` protocol behave when a request omits `maxTokens`? → A: Supply a default `max_tokens` (`4096`, or the model's configured output limit if known) whenever `maxTokens` is omitted, while honoring explicit `maxTokens` or `http.body.max_tokens`.
- Q: When `schema` (structured output) is passed to `ai.loop` alongside normal `tools`, how should `toolChoice` and a step that finishes without calling the hidden structured-output tool behave? → A: Use `"auto"` (or caller's `toolChoice` on step 1) when normal `tools` accompany `schema` in `ai.loop`, force the hidden tool on `generate`/`stream`/`object` (or `loop` with no normal tools), and fail with `AIError` (`partial`) if the model finishes without calling the hidden tool.
- Q: How should the Anthropic `Messages` cache compiler handle a request that explicitly supplies more than 4 manual `CacheHint` markers? → A: Fail fast prior to network I/O with `AIError` (`invalid-request`) if manual `CacheHint` markers alone exceed 4; otherwise preserve all manual hints and fill up to the 4-breakpoint limit with automatic slots.
- Q: When a model returns multiple tool calls in a single `ai.loop` step, in what order and concurrency should those tools execute and emit `tool-result` events? → A: Execute the step's tool calls concurrently and emit `tool-result` events and `Message.tool` parts in the original tool-call declaration order.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Core Wire Protocols & Provider Entrypoints (Priority: P1)

As an application or agent developer using `@openagent/ai`, I want to execute streaming and non-streaming text requests against OpenAI (`Responses` and `ChatCompletions`), Anthropic (`Messages`), Google (`Gemini`), and compatible custom endpoints (`openaiCompatible`, `anthropicCompatible`) through unified provider and protocol entrypoints (`@openagent/ai/providers` and `@openagent/ai/apis`), so that every model conversation yields uniform events, usage metrics, finish reasons, error classifications, and optional raw provider frames without changing application code per provider.

**Why this priority**: Real wire protocol encoding/decoding and core provider bindings are essential to connect the runtime foundation to actual LLM backends while preserving uniform cross-provider behavior.

**Independent Test**: Can be fully tested offline using `compileRequest` to inspect compiled request URLs, headers, and bodies alongside a mock `fetch` transport returning recorded SSE/JSON fixture payloads for each of the four protocols and five providers.

**Acceptance Scenarios**:

1. **Given** a model constructed from `openai`, `anthropic`, `google`, `openaiCompatible`, or `anthropicCompatible` (selecting default or explicit protocol routes such as `{ api: "chat-completions" }` or `{ api: "responses" }`), **When** a request is compiled or executed over HTTP/SSE, **Then** the request targets the provider's expected endpoint, injects resolved credentials lazily, layers options in strict order (`portable -> affinity -> native -> http`), and normalizes streamed frames into canonical `StreamEvent`, `Usage`, and `Finish` structures.
2. **Given** an `openaiCompatible` or `anthropicCompatible` provider configured without a `baseURL`, **When** a model request is evaluated, **Then** the request fails fast prior to network I/O with a normalized `AIError` indicating missing configuration.
3. **Given** a streaming request with `includeRaw: true`, **When** provider SSE frames arrive, **Then** each parsed JSON frame is emitted as `{ type: "raw", data }` in arrival order immediately before the normalized `StreamEvent` items derived from that frame; when `includeRaw` is omitted or `false`, or when executing `generate`, raw frames are not emitted or retained.
4. **Given** an HTTP error status, provider error payload, rate-limit header, or mid-stream error frame (including Anthropic invalid thinking signature rejections), **When** processed by any of the four protocols, **Then** the failure normalizes into an `AIError` with the appropriate `details.kind` (`rate-limit`, `quota-exceeded`, `context-overflow`, `payload-too-large`, `invalid-reasoning`, `invalid-request`, `auth`, `content-filter`, `provider`, etc.), accurate `isRetryable`, and preserved `status`, `code`, `retryAfterMs`, and `parameter` metadata.
5. **Given** a multi-turn conversation containing assistant reasoning/thinking blocks (with signatures or encrypted payloads) and tool calls/results, **When** replayed in subsequent requests to the same protocol, **Then** all protocol-specific replay artifacts (such as thinking signatures, encrypted reasoning content, and Gemini thought signatures) are preserved faithfully.

---

### User Story 2 - Multi-Step Tool Definition, Execution Loop & Result Collection (Priority: P1)

As an agent builder, I want to define strongly typed tools using Effect Schema, Standard Schema (with Standard JSON Schema), or raw JSON Schema and orchestrate multi-step tool execution via `ai.loop` and `ai.collect`, so that models can iteratively invoke tools, recover from malformed arguments or tool failures, respect step/stop guards, and produce clean conversation histories.

**Why this priority**: Autonomous tool execution loops are the primary execution pattern for coding agents and workflows, and both the Promise and Effect surfaces rely on reliable multi-step orchestration.

**Independent Test**: Can be fully tested offline with scripted multi-turn responses (via `TestLLM` or mock `fetch`) verifying schema validation, compile-time and runtime `toolChoice` enforcement, `step-start`/`step-finish` lifecycle events, invalid JSON argument recovery, `length` early termination, `until` termination, `AbortSignal` propagation, and `ai.collect` aggregation.

**Acceptance Scenarios**:

1. **Given** tools created via `tool()` using Effect Schema, Standard Schema (implementing Standard JSON Schema), or raw JSON Schema, **When** included in a request's `tools` array or dictionary object (`{ toolName: tool }`), **Then** dictionary inputs normalize into an ordered array preserving insertion order, tool definitions are transmitted in that exact order, duplicate or mismatched dictionary-key tool names fail fast before sending, and a Standard Schema missing Standard JSON Schema fails validation immediately.
2. **Given** a `toolChoice` of `{ type: "tool", name }` or `"required"` on `ai.loop`, **When** the loop executes multiple steps, **Then** the tool name is checked against the request's tools (at compile time for typed tools and prior to network I/O at runtime), the forced `toolChoice` is sent on the first step only, and subsequent steps automatically revert to `"auto"`.
3. **Given** a multi-step tool interaction run through `ai.loop`, **When** the caller consumes the stream or folds it with `ai.collect`, **Then** each model call emits `step-start` and `step-finish` (with step `reason` and `usage`), executed tools emit `tool-result` events (capturing thrown/rejected errors as error results), a single terminal `finish` carries the final assistant message and cumulative `usage`, and `ai.collect` returns `{ message, steps, messages, usage, finish }`.
4. **Given** a model step that emits malformed/non-JSON tool arguments or triggers a tool execution exception, **When** processed by `ai.loop`, **Then** the invalid JSON parse failure or tool exception is returned to the model as an error `tool-result` so the model can retry on the next step rather than crashing the loop.
5. **Given** a model step whose finish reason is `"length"` (output token limit reached) or where the `until` predicate returns `true`, **When** that step completes, **Then** the loop terminates immediately without executing any tool calls returned in that step.

---

### User Story 3 - Schema-Validated Structured Output (Priority: P2)

As a developer extracting structured data from models, I want to pass a `schema` to `ai.object`, `ai.generate`, `ai.stream`, or `ai.loop`, so that the model responds with validated, typed structured data through hidden tool-call conversion, integrates cleanly into conversation history, and surfaces partial results on decode failures.

**Why this priority**: Typed structured extraction is a core capability needed across agent planning, classification, and UI/API pipelines, building directly on the tool-calling and schema layers.

**Independent Test**: Can be tested independently offline by providing fixture responses that invoke the hidden structured-output tool (alone, alongside other tools in a loop step, or with invalid JSON/schema payloads) and asserting decoded `object` values, transformed `message` history parts, and `AIError` `partial` payloads.

**Acceptance Scenarios**:

1. **Given** a request to `ai.object`, `ai.generate`, `ai.stream`, or `ai.loop` with a `schema` (Effect Schema, Standard Schema with Standard JSON Schema, or raw JSON Schema), **When** the model returns a valid answer via the hidden structured-output tool call, **Then** `ai.object` resolves directly to the decoded value, `generate`/`collect` populate `object`, and `stream`/`loop` attach `object` onto the `finish` event.
2. **Given** a single-turn structured output response (`generate`, `stream`, or `object`) or a `loop` step calling only the hidden tool, **When** the returned assistant `message` is inspected, **Then** the hidden tool call has been converted into a text part holding the serialized JSON answer so the message can be replayed directly in future conversation turns.
3. **Given** an `ai.loop` step where the model invokes both the hidden structured-output tool and one or more normal tools, **When** that step finishes and structured output decodes cleanly, **Then** the normal tools still execute, the hidden tool call remains in `message` paired with a plain success result (so every tool call in history has a result), and the loop terminates after that step without issuing another model call.
4. **Given** a response whose hidden structured-output payload fails JSON parsing or schema validation, or where the model finishes without invoking the hidden structured-output tool at all, **When** decoded, **Then** the operation fails with a typed `AIError` whose `partial` property contains the unvalidated response (`{ message, usage?, finish }`), and in `ai.loop`, no other tools from that failed step are executed.

---

### User Story 4 - Prompt Caching Wire Markers & Cache Usage Normalization (Priority: P2)

As a cost- and latency-conscious developer, I want requests to emit provider-appropriate prompt caching controls (`cache: "auto"`, `"none"`, granular policy, `ttl`, and manual `CacheHint` markers) and normalize cache token counts into `Usage`, so that long tool definitions, system prompts, and multi-turn histories reuse cached prefixes automatically without manual wire formatting.

**Why this priority**: Prompt caching significantly reduces token cost and latency in multi-step tool loops and depends on deterministic tool/system/message breakpoint placement at the wire-protocol level.

**Independent Test**: Can be tested independently using `compileRequest` across `Messages`, `Responses`, `ChatCompletions`, and `Gemini` with combinations of `"auto"`, `"none"`, granular `CachePolicy`, `ttl`, and inline `CacheHint`s (including >4 manual/auto hints on Anthropic), plus mock response fixtures asserting `cacheReadInputTokens` and `cacheWriteInputTokens`.

**Acceptance Scenarios**:

1. **Given** an Anthropic `Messages` request with `cache: "auto"` (the default), **When** compiled, **Then** up to 4 `cache_control` (`{ type: "ephemeral" }`) breakpoints are placed across the last tool definition, the first system part, the last distinct system part, and the final message boundary; when `cache: "none"` is set, no automatic markers are emitted.
2. **Given** an Anthropic `Messages` request containing manual `CacheHint`s on system, tool, text, or tool-result parts alongside automatic or granular caching, **When** compiled, **Then** manual hints are preserved first, total breakpoints never exceed Anthropic's 4-breakpoint cap, and automatic/granular breakpoints fill only the remaining available slots (respecting `{ tools?, system?, messages?, ttl? }` overrides).
3. **Given** a request specifying `cache: { ttl }` to `Messages`, `Responses`, or `ChatCompletions`, **When** compiled, **Then** `Messages` attaches `ttl` on emitted `cache_control` markers, while `Responses` and `ChatCompletions` map `"24h"` to `prompt_cache_retention: "24h"` and any other duration to `prompt_cache_options: { ttl }` (with `"auto"` emitting no inline markers on `Responses`, `ChatCompletions`, or `Gemini`).
4. **Given** provider responses reporting cached token metrics (Anthropic `cache_read_input_tokens` / `cache_creation_input_tokens`, OpenAI `cached_tokens`, Gemini `cachedContentTokenCount`), **When** normalized into `Usage`, **Then** `cacheReadInputTokens` and `cacheWriteInputTokens` populate consistently across all protocols while preserving provider-specific raw usage under `native`.

---

### Edge Cases

- What happens when a request sends a modality or capability that a wire protocol does not support (e.g., an unsupported media type or `Media.ref` belonging to a different provider)? The protocol compiler must fail fast before network I/O with a normalized `AIError` (`details.kind: "unsupported"` or `"invalid-request"`), never silently dropping input.
- What happens when `ChatCompletions` or `Responses` receives an assistant message containing Anthropic-only reasoning blocks, or `Messages` receives a non-matching provider compaction/reasoning artifact? Unsupported or foreign provider artifacts must fail explicitly before sending or normalize cleanly where documented, without corrupting history.
- What happens when a stream ends prematurely without a terminal finish event (e.g., dropped SSE connection or `[DONE]` without final chunk)? The protocol decoder must surface a normalized `AIError` or valid terminal `Finish` according to transport failure semantics without hanging indefinitely.
- What happens when `ai.loop` runs on a request that specifies a forced `toolChoice: { type: "tool", name: "missing" }` where `"missing"` is not in `tools`? Runtime validation must fail immediately with `AIError` (`details.kind: "invalid-request"`) prior to the first model request, even for untyped callers.
- What happens when a tool's `output` schema fails validation on the value returned by `execute`? The loop treats it as a tool failure and feeds an error `tool-result` back to the model (rather than passing invalid unvalidated output or crashing the loop silently).
- What happens when an Anthropic request has 4 manual `CacheHint`s and `cache: "auto"`? All 4 manual breakpoints are kept, 0 automatic breakpoints are added, and total `cache_control` markers never exceed 4. If manual `CacheHint`s alone exceed 4 on an Anthropic `Messages` request, compilation fails fast prior to network I/O with `AIError` (`details.kind: "invalid-request"`).
- What happens when `ttl` is combined with `cache: { messages: false }` or `{ tools: false, system: false }`? Only the enabled sections receive `cache_control` markers (with that `ttl` on Anthropic), while disabled sections receive none.
- What happens when `ai.loop` is aborted via `AbortSignal` while a tool's `execute` is in progress? The tool's `signal` is aborted, the stream terminates cleanly with cleanup, and in-flight HTTP calls are cancelled.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The package MUST export `@openagent/ai/apis` providing the four core language wire protocols: `ChatCompletions`, `Responses`, `Messages`, and `Gemini`, each implementing request compilation (`compileRequest`-compatible) and HTTP/SSE streaming execution; `Messages` MUST default `max_tokens` to `4096` (or the model's configured output limit when defined) whenever `maxTokens` is omitted while honoring explicit `maxTokens` and `http.body.max_tokens`.
- **FR-002**: Each wire protocol MUST normalize provider HTTP/SSE responses into canonical `StreamEvent` items, normalized `Usage` (including `inputTokens`, `outputTokens`, `totalTokens`, optional `cacheReadInputTokens`, `cacheWriteInputTokens`, `contextTokens`, and `native` raw usage), and normalized `Finish` (`reason`: `"stop" | "length" | "tool-calls" | "content-filter" | "error" | "unknown"`, optional `detail`, optional `raw`).
- **FR-003**: Each wire protocol MUST normalize HTTP status errors, provider error payloads, and mid-stream error frames into `AIError` with accurate `details.kind` (covering all 12 kinds, including `invalid-reasoning` for Anthropic invalid thinking block signatures), `isRetryable`, `status`, `code`, `retryAfterMs`, and `parameter`.
- **FR-004**: When `includeRaw: true` is set on a streaming or loop request, each protocol MUST emit `{ type: "raw", data }` events carrying each parsed JSON provider frame in arrival order immediately before the normalized `StreamEvent` items produced from that frame; raw frames MUST NOT be emitted when `includeRaw` is falsy or during `generate`.
- **FR-005**: The package MUST export `@openagent/ai/providers` providing `openai`, `anthropic`, `google`, `openaiCompatible`, `anthropicCompatible`, and `Provider` constructed via `Provider.make` and `api.with`:
  - `openai` defaults to `Responses` and supports `{ api: "chat-completions" }`, reading `OPENAI_API_KEY` lazily unless overridden or `apiKey: false`.
  - `anthropic` uses `Messages`, reading `ANTHROPIC_API_KEY` lazily (or `authToken`) unless overridden or `apiKey: false`.
  - `google` uses `Gemini`, reading `GEMINI_API_KEY` / `GOOGLE_GENERATIVE_AI_API_KEY` lazily unless overridden or `apiKey: false`.
  - `openaiCompatible` requires `baseURL` (`requireBaseURL: true`), defaults to `ChatCompletions`, and supports `{ api: "responses" }`.
  - `anthropicCompatible` requires `baseURL` (`requireBaseURL: true`) and uses `Messages`.
- **FR-006**: `tool()` MUST be exported from both `@openagent/ai` (async/Promise `execute`) and `@openagent/ai/effect` (Effect `execute`), accepting `name`, `description`, `input`, optional `output`, and `execute(args, { signal })`:
  - `input` MUST support Effect Schema, Standard Schema (requiring Standard JSON Schema support; failing immediately if absent), and raw JSON Schema objects (delivering `unknown` arguments).
  - `output` MUST validate tool execution return values when defined with Effect Schema or Standard Schema, or attach schema metadata when paired with raw JSON Schema.
- **FR-007**: Requests MUST accept `tools` as either an ordered array or a dictionary object (`{ toolName: tool }`) normalized into an ordered array in insertion order (preserving exact declaration order for cache prefix stability), reject duplicate tool names or dictionary keys that mismatch `tool.name` before network I/O (`AIError` with `invalid-request`), and support `toolChoice` (`"auto" | "none" | "required" | { type: "tool", name }`) with compile-time tool-name checking for `tool()` definitions and runtime pre-flight validation rejecting unknown tool names.
- **FR-008**: `ai.loop` MUST be exported on both `@openagent/ai` (returning `AsyncIterable<StreamEvent>`) and `@openagent/ai/effect` (returning `Stream<StreamEvent, AIError>`), and MUST:
  - Emit `step-start` before each model call and `step-finish` (with step `reason` and `usage`) after each model call (`ai.stream` MUST NOT emit step events).
  - Execute a step's tool calls concurrently, emit `tool-result` events and `Message.tool` parts in original tool-call declaration order (capturing thrown/rejected tool errors, validation failures, and invalid JSON tool arguments as error tool results returned to the model), and forward `AbortSignal`/interruption to both model streams and running tools.
  - Apply a forced `toolChoice` (`{ type: "tool", name }` or `"required"`) on the first step only, reverting to `"auto"` on subsequent steps.
  - Terminate immediately without executing tool calls when a step finishes with `finish.reason === "length"` or when `until` evaluates to `true`.
  - Emit one terminal `finish` event carrying the final assistant `message`, the final step's `reason`, and `usage` summed across all steps.
- **FR-009**: `ai.collect` MUST be exported on both `@openagent/ai` and `@openagent/ai/effect`, folding a stream from `ai.stream` or `ai.loop` into `{ message, steps, messages, usage, finish, object? }` where `messages` contains each step's assistant message and matching tool-result messages in conversation order.
- **FR-010**: Structured output via `schema` MUST be supported on `ai.object`, `ai.generate`, `ai.stream`, and `ai.loop` (accepting Effect Schema, Standard Schema with Standard JSON Schema, or raw JSON Schema) by lowering to a hidden tool call:
  - `ai.object` returns the decoded structured value directly; `generate`, `collect`, and `stream`/`loop` `finish` events expose `object`.
  - Requests with `schema` and no user `tools` (`generate`, `stream`, `object`, or tool-free `loop`) MUST force the hidden structured-output tool; when normal `tools` are present in `ai.loop`, `toolChoice` MUST default to `"auto"` (or apply the caller's `toolChoice` on step 1 only) so normal tools can run across intermediate steps.
  - The hidden tool call MUST convert into a JSON text part in the returned assistant `message`, except when an `ai.loop` step invokes both the hidden tool and normal tools — in which case normal tools execute, the loop ends after that step, and the hidden call stays in `message` paired with a plain success result.
  - Decode failure, validation failure, or finishing without invoking the hidden tool MUST produce an `AIError` whose `partial` field holds the unvalidated response (`{ message, usage?, finish }`) and MUST prevent other tools in that `loop` step from executing.
- **FR-011**: Prompt caching MUST translate `cache` settings (`"auto"` default, `"none"`, granular `CachePolicy` `{ tools?, system?, messages?, ttl? }`, and inline `CacheHint` `{ type: "ephemeral", ttl? }`) to wire-protocol controls:
  - `Messages` MUST emit `cache_control` markers (`{ type: "ephemeral", ttl? }`) honoring Anthropic's strict 4-breakpoint cap: if manual `CacheHint` markers alone exceed 4, compilation MUST fail fast prior to network I/O with `AIError` (`invalid-request`); otherwise all manual hints MUST be preserved first and remaining slots up to 4 filled across last tool, first system part, last distinct system part, and final/granular message target.
  - `Responses` and `ChatCompletions` MUST treat `"auto"` as a marker no-op, map `ttl: "24h"` to `prompt_cache_retention: "24h"`, and map other `ttl` values to `prompt_cache_options: { ttl }`.
  - `Gemini` MUST treat `"auto"` as a marker no-op.
  - All four protocols MUST normalize reported cache hit/write tokens into `Usage.cacheReadInputTokens` and `Usage.cacheWriteInputTokens`.
- **FR-012**: A comprehensive offline deterministic test suite MUST verify all four protocols, all five providers, tool loop edge cases, structured output flows, and prompt cache marker/usage rules via `compileRequest` and mock `fetch` SSE/JSON fixtures without live provider keys.
- **FR-013**: Compaction (`ai.compact`, checkpoint/in-band compaction), freeform tools, WebSocket Responses transport, media generation modalities beyond existing fail-fast guards, additional providers beyond the five core providers, and Tauri/sidecar/React UI layers MUST remain out of scope for this feature slice.

### Key Entities *(include if feature involves data)*

- **Wire Protocol (`ApiDescriptor` / Protocol Runtime)**: Data-driven protocol definition (`ChatCompletions`, `Responses`, `Messages`, `Gemini`) encapsulating endpoint compilation, header/auth injection, option layering, SSE frame decoding, raw frame pass-through, error normalization, and cache marker lowering.
- **Provider Factory (`openai`, `anthropic`, `google`, `openaiCompatible`, `anthropicCompatible`)**: Declarative provider builder built via `Provider.make` and `api.with` producing serializable model records bound to default or selected wire APIs.
- **Tool Definition (`ToolDefinition` / `ExecutableTool`)**: Named, ordered tool contract holding validated `input`/`output` schema (Effect Schema, Standard Schema with Standard JSON Schema, or JSON Schema) and an async or Effect execution handler.
- **Loop Step & Collected Result**: Per-step lifecycle record (`{ message, usage?, finish }`) emitted via `step-start`/`step-finish` and aggregated by `ai.collect` into cumulative `usage`, step sequence, and replay-ready `messages`.
- **Structured Output Schema & Partial Error**: Hidden-tool schema contract decoding model output into typed values or attaching `{ message, usage?, finish }` onto `AIError.partial` upon decode failure.
- **Cache Policy & CacheHint**: Request-level (`"auto"`, `"none"`, or `{ tools?, system?, messages?, ttl? }`) and part-level (`{ type: "ephemeral", ttl? }`) caching controls governing wire marker placement and lifetime hints.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of the four core wire protocols (`ChatCompletions`, `Responses`, `Messages`, `Gemini`) and five core providers (`openai`, `anthropic`, `google`, `openaiCompatible`, `anthropicCompatible`) compile requests and decode streaming/non-streaming fixture payloads into identical normalized `StreamEvent`, `Usage`, `Finish`, and `AIError` shapes offline.
- **SC-002**: 100% of invalid pre-flight conditions (missing base URL on compatible providers, duplicate tool names, unknown forced tool choice name, schema missing JSON Schema capability, unsupported capabilities) fail deterministically prior to issuing any outbound network call (`0` transport requests).
- **SC-003**: 100% of tool loop edge cases (multi-step execution, invalid JSON tool arguments feedback, thrown tool errors, early-stop predicate termination, output-token-limit early termination without tool execution, first-step-only forced tool choice, cancellation propagation, and step/usage/message collection) pass deterministically on both asynchronous and effectful surfaces.
- **SC-004**: 100% of structured output modes (direct value extraction, generation, streaming, loop execution standalone and alongside normal tools, and decode-failure partial error preservation with skipped peer tools) behave consistently across all three supported schema formats.
- **SC-005**: 100% of Anthropic prompt caching configurations (`"auto"`, `"none"`, granular policy, lifetime hints, and manual cache hints) respect the strict 4-breakpoint ceiling while OpenAI cache retention/lifetime mapping and cross-protocol cache token normalization match deterministic fixture expectations.
- **SC-006**: 100% of the feature test suite executes offline with zero live provider credentials, keeping strict static type safety, zero internal runtime type leakage on the standard async surface, and UI/desktop-shell package isolation intact.

## Assumptions

- **Foundation Dependency**: This feature builds directly on the Feature 01 runtime, schema contracts (`LLMRequest`, `Message`, `StreamEvent`, `Usage`, `Finish`, `AIError`, `Secret`), `Provider.make`/`Api.make`/`api.with`, `RequestExecutor`, and `@openagent/ai/testing` harness in `packages/ai`.
- **Provider Subpath Exports**: Feature 02 focuses on the `@openagent/ai/apis` and `@openagent/ai/providers` entrypoints as requested; individual per-provider subpath exports (e.g., `@openagent/ai/providers/openai/responses`) and static bundled `models.dev` catalogs are deferred unless needed by downstream slices.
- **Schema Validation Libraries in Tests**: Standard Schema compatibility can be verified offline using lightweight Standard Schema + Standard JSON Schema test fixtures (or an installed Standard Schema library such as Zod v4+) without requiring external runtime services.
- **Out-of-Scope Boundaries**: Compaction, freeform tools, WebSocket Responses transport, non-text media generation modalities, additional providers beyond the five core providers, and Tauri/sidecar/React UI integration remain explicitly out of scope.
