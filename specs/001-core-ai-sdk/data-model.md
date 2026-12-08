# Data Model & Canonical Schemas: `@openagent/ai` Core Runtime

**Feature**: `001-core-ai-sdk` | **Date**: 2026-12-07 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/spec.md)

## 1. Canonical Schema Entities (`effect/Schema`)

### 1.1 `GenerationOptions` & `HttpOptions` & `CacheSetting`

- **`GenerationOptions`** (portable knobs):
  - `maxTokens?: number` (positive integer)
  - `temperature?: number`
  - `topP?: number`
  - `topK?: number`
  - `frequencyPenalty?: number`
  - `presencePenalty?: number`
  - `seed?: number`
  - `stop?: ReadonlyArray<string>`
- **`HttpTimeout`**: `number | false | { total?: number; headers?: number; chunk?: number }` (milliseconds)
- **`HttpOptions`**:
  - `headers?: Record<string, string>`
  - `query?: Record<string, string | number | boolean>`
  - `body?: Record<string, unknown>`
  - `timeout?: HttpTimeout`
  - `fetch?: typeof globalThis.fetch` (request-only; omitted on model/route definitions)
  - `encoding?: string`
  - `tls?: Record<string, unknown>`
- **`CachePolicy` / `CacheSetting`**:
  - `"auto"` (default) | `"none"` | `{ tools?: boolean; system?: boolean; messages?: false | "latest-user-message" | "latest-assistant" | { tail: number }; ttl?: string }`
  - `CacheHint`: `{ type: "ephemeral"; ttl?: string }` (schema slot preserved on parts; protocol marker emission deferred out of Feature 01).

### 1.2 `Message` & Parts

- **`MessageRole`**: `"user" | "assistant" | "tool"`
- **Content Parts**:
  - `TextPart`: `{ type: "text"; text: string; cache?: CacheHint; native?: Record<string, unknown> }`
  - `ReasoningPart`: `{ type: "reasoning"; text: string; signature?: string; redacted?: boolean; native?: Record<string, unknown> }`
  - `MediaPart`: `{ type: "media"; media: Media.Asset; mediaType?: string; filename?: string; native?: Record<string, unknown> }`
  - `ToolCallPart`: `{ type: "tool-call"; id: string; name: string; input: unknown; providerExecuted?: boolean; native?: Record<string, unknown> }`
  - `ToolResultPart`: `{ type: "tool-result"; id: string; name: string; output: unknown; isError?: boolean; providerExecuted?: boolean; cache?: CacheHint; native?: Record<string, unknown> }`
- **`Message` Variants**:
  - `UserMessage`: `{ role: "user"; content: ReadonlyArray<TextPart | MediaPart> }`
  - `AssistantMessage`: `{ role: "assistant"; content: ReadonlyArray<TextPart | ReasoningPart | MediaPart | ToolCallPart>; native?: Record<string, unknown> }`
  - `ToolMessage`: `{ role: "tool"; content: ReadonlyArray<ToolResultPart> }`
- **Static Helpers**:
  - `Message.user(...)`, `Message.assistant(...)`, `Message.tool(...)`
  - `Message.text(message): string` — concatenates visible `TextPart` strings.
  - `Message.reasoning(message): string` — concatenates `ReasoningPart` text.
  - `Message.toolCalls(message): ReadonlyArray<ToolCallPart>` — extracts `ToolCallPart` entries.

### 1.3 `Media.Source` & `Media.Asset`

- **`Media.Source`** (serializable union):
  - `{ type: "bytes"; bytes: Uint8Array; mediaType: string }`
  - `{ type: "base64"; data: string; mediaType: string }`
  - `{ type: "url"; url: string; mediaType?: string }`
  - `{ type: "ref"; provider: string; id: string; mediaType?: string }`
  - `{ type: "file"; path: string; mediaType?: string }`
- **`Media.Asset`**:
  - `source: Media.Source`
  - `mediaType: string` (inferred via magic-byte sniffing for bytes/base64/dataUrl or explicit `mediaType`, falling back to `"application/octet-stream"` when unknown)
  - `middleware?: HttpMiddleware | FetchMiddleware` (populated automatically for same-origin provider results or explicitly via `Media.url(url, { middleware })`)
  - `origin?: string` (provider origin recorded when created from a provider result)
  - Methods (Effect surface): `bytes()`, `base64()`, `dataUrl()`, `materialize()`, `stream()`
  - Root helpers (`@openagent/ai`): `ai.bytes(asset)`, `ai.base64(asset)`, `ai.dataUrl(asset)`, `ai.materialize(asset)`, `ai.chunks(asset)`, `ai.file(path)`, `ai.write(asset, path)`
- **Lifecycle / State Transitions**:
  - `Unresolved` -> `Materializing` (single-flight promise/effect cache) -> `Cached(bytes)` | `Failed(AIError)`
  - `Media.ref(provider, id)` -> calling `bytes()`, `base64()`, `dataUrl()`, `materialize()`, or `chunks()` transitions directly to `Failed(AIError)` (`details.kind: "unsupported"` / `UnsupportedOperation`).

### 1.4 `LLMRequest` & `GenerationResponse`

- **`LLMRequest`**:
  - `model: ModelRecord` (must satisfy `kind === "language"` for text operations; non-language models fail fast with `UnsupportedOperation`)
  - `system?: ReadonlyArray<TextPart>` (normalized from `string | ReadonlyArray<string | TextPart>`)
  - `messages: ReadonlyArray<Message>` (normalized from ergonomic `prompt` OR `messages`; supplying **both** `prompt` and `messages` fails validation with `InvalidRequest`)
  - `cache: CacheSetting` (defaults to `"auto"`)
  - `affinity?: string`
  - `native?: Record<string, unknown>` (model-typed via generic parameter `M`)
  - `http?: HttpOptions`
  - Portable fields from `GenerationOptions`: `maxTokens`, `temperature`, `topP`, `topK`, `frequencyPenalty`, `presencePenalty`, `seed`, `stop`
  - `includeRaw?: boolean` (default `false`)
- **`Usage`**:
  - `inputTokens?: number`
  - `outputTokens?: number`
  - `totalTokens?: number`
  - `reasoningTokens?: number`
  - `cacheReadInputTokens?: number`
  - `cacheWriteInputTokens?: number`
  - `contextTokens?: number`
  - `cost?: number`
  - `native?: Record<string, unknown>`
- **`FinishReason`**: `"stop" | "length" | "tool-calls" | "content-filter" | "error" | "unknown"`
- **`Finish`**: `{ reason: FinishReason; detail?: string; raw?: string; native?: Record<string, unknown> }`
- **`GenerationResponse`**: `{ message: AssistantMessage; usage?: Usage; finish: Finish }`

### 1.5 `StreamEvent`

Discriminated union keyed on `type`:
- `{ type: "raw"; data: unknown }` (emitted only when `includeRaw: true`)
- `{ type: "text-start"; id: string }`
- `{ type: "text-delta"; id: string; text: string }`
- `{ type: "text-end"; id: string }`
- `{ type: "reasoning-start"; id: string }`
- `{ type: "reasoning-delta"; id: string; text: string }`
- `{ type: "reasoning-end"; id: string }`
- `{ type: "media"; asset: Media.Asset }`
- `{ type: "tool-call-start"; id: string; name: string }`
- `{ type: "tool-call-delta"; id: string; delta: string }`
- `{ type: "tool-call"; id: string; name: string; input: unknown; providerExecuted?: boolean }`
- `{ type: "finish"; finish: Finish; usage?: Usage; message?: AssistantMessage }`

### 1.6 `AIError` & 12-Variant `details.kind` Taxonomy

- **`AIError` Properties**:
  - `details: AIErrorDetails` (discriminated union by `kind`)
  - `isRetryable: boolean`
  - `status?: number`
  - `code?: string`
  - `retryAfterMs?: number`
  - `message: string`
  - `reason: unknown` (typed reason class such as `UnsupportedOperation`, `InvalidRequest`, `ContentPolicyError`, or original underlying `Error`/`cause`)

| `details.kind` | Default `isRetryable` | Variant-Specific Fields | Typical Trigger / Reason Mapping |
|---|---|---|---|
| `"rate-limit"` | `true` | `status?`, `code?`, `retryAfterMs?` | HTTP 429 / provider throttle |
| `"quota-exceeded"` | `false` | `status?`, `code?` (`retryAfterMs?`) | Billing/plan exhaustion |
| `"context-overflow"` | `false` | `status?`, `code?` | Input exceeds context window |
| `"payload-too-large"` | `false` | `status?`, `code?` | HTTP 413 / body exceeds size limit |
| `"invalid-reasoning"` | `false` | `status?`, `code?` | Rejected thinking block / signature |
| `"invalid-request"` | `false` | `status?`, `code?`, `parameter?` | Bad input, conflicting `prompt`+`messages`, `InvalidRequest` |
| `"auth"` | `false` | `status?`, `code?` | Missing/invalid credential (`Secret`), HTTP 401/403 |
| `"content-filter"` | `false` | `status?`, `code?` | Safety/policy rejection, `ContentPolicyError` |
| `"provider"` | `true` | `status?`, `code?`, `retryAfterMs?` | HTTP 5xx, malformed upstream payload, unexpected provider error |
| `"timeout"` | `true` | `timeoutMs?` | Request, header, or chunk deadline elapsed |
| `"network"` | `true` | `code?` | Connection failure (`ECONNRESET`, DNS, fetch reject) |
| `"unsupported"` | `false` | `operation?` | Unsupported model kind/modality/capability, `UnsupportedOperation` (pre-I/O) |

*(Note: Explicit caller `AbortSignal` interruption or post-`dispose()` invocation on `AI.make()` yields a non-retryable `AIError` with preserved `cause`.)*

### 1.7 `Secret`, `Provider`, `Api`, & `ModelRecord`

- **`Secret`**:
  - Opaque credential wrapper backed by private storage (`WeakMap` / private `#raw`).
  - `String(s)`, `s.toString()`, `JSON.stringify(s)`, and `util.inspect(s)` return `"<redacted>"`.
  - `Secret.value(s): string` extracts raw credential only at request dispatch time.
- **`ProviderAuth`**:
  - `{ type: "api-key"; env: ReadonlyArray<string>; header: string; prefix: string; authToken?: boolean }` (constructed via `Provider.apiKey(...)`)
  - Or `false` (`apiKey: false`, skips env lookup and sends no auth header).
- **`ModelKind`**: `"language" | "image" | "video" | "speech" | "transcription" | "decision" | "embedding"`
- **`ApiDefinition<Kind, NativeOpts>`**:
  - Plain descriptor `{ name: string; kind: Kind; baseURL?: string; metadataKey?: string; auth?: ProviderAuth; query?: Record<string, string>; options?: NativeOpts; compatibility?: Record<string, unknown>; capabilities?: Record<string, boolean>; stream: ... }`
  - `api.with(overrides)` returns a shallow-merged immutable copy.
- **`ModelRecord<Kind, NativeOpts>`** (plain serializable record):
  - `{ kind: Kind; id: string; provider: string; api: ApiDescriptor; auth?: ProviderAuth | false; apiKey?: Secret | false; baseURL?: string; headers?: Record<string, string>; body?: Record<string, unknown>; native?: NativeOpts }`
  - Plain object spread (`{ ...model, id: "other" }`) works without prototype loss.
- **Kind-Gated Provider Accessors**:
  - `provider.model(id, opts?)` (language), `provider.image(id, opts?)`, `provider.video(id, opts?)`, `provider.speech(id, opts?)`, `provider.transcription(id, opts?)`, `provider.decision(id, opts?)`, `provider.embedding(id, opts?)`.
  - At the TypeScript level, accessors exist only for `Kind`s defined in `apis`; at runtime, calling an unsupported kind or API mismatch fails fast with `AIError` (`details.kind: "unsupported"` / `UnsupportedOperation`).

### 1.8 Client Lifecycle & Test Harness State

- **`AI.make(...)` Client Lifecycle**:
  - `Active` -> `dispose()` called -> `Disposed` (idempotent; interrupts active fibers via `ManagedRuntime.dispose()`, aborts active `AbortController`s, and causes subsequent calls to reject immediately with `AIError`).
- **`TestLLM` State (`@openagent/ai/testing`)**:
  - `queue: Array<ScriptedResponse>` (FIFO; exhausted without fallback -> immediate Effect defect)
  - `fallback?: ScriptedResponse | ((req: LLMRequest) => ScriptedResponse)` (set via `always` / `serve` / layer option; `always` and `serve` replace each other without clearing `queue`)
  - `recorded: Array<RecordedRequest>` (snapshots returned by `requests()`; `transformRequest` modifies only observation)
  - `waiters: Array<{ targetCount: number; deferred: Deferred<void> }>` (triggered on request arrival)
  - `gates: Set<Gate>` (`started` counter/notifications + `release` Effect; auto-released on Scope finalizer)
