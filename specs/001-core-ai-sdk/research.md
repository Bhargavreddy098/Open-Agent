# Research & Technical Decisions: Core `@openagent/ai` SDK Runtime & Testing Harness

**Feature**: `001-core-ai-sdk` | **Date**: 2026-12-07 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/spec.md)

## 1. Bun Monorepo Workspace & Strict ESM TypeScript Tooling

- **Decision**: Initialize a Bun workspace monorepo at repository root (`package.json` with `"workspaces": ["packages/*"]`) and scaffold `packages/ai` (`@openagent/ai`) as an ESM-only (`"type": "module"`) TypeScript package with `strict: true`, `noUncheckedIndexedAccess: true`, `exactOptionalPropertyTypes: true`, and `moduleResolution: "bundler"`.
- **Rationale**: Bun `1.4.5` is installed in the environment, natively executes TypeScript ESM tests via `bun test`, resolves workspace packages, and meets Constitution Principle I & III requirements (`Bun/TypeScript`, ESM-only, `strict: true`, zero `any`). Splitting `tsconfig.base.json` at root and `packages/ai/tsconfig.json` keeps future sidecar/UI packages consistent while isolating `packages/ai` from DOM/React/Tauri lib types.
- **Alternatives Considered**:
  - `npm`/`pnpm` workspaces + `vitest`: Adds extra test runner dependencies when Bun's built-in test runner and package manager are already mandated by the constitution.
  - CommonJS dual build: Forbidden by Constitution Principle III (`ESM-only`, no `require`).

## 2. Effect Runtime & Dual Public Surface (`@openagent/ai` vs `@openagent/ai/effect`)

- **Decision**: Build internal SDK services, layers, streams, and schemas on `effect` + `@effect/platform`, and wrap them in a dedicated Promise/`AsyncIterable` facade at the root entrypoint (`@openagent/ai`) using `ManagedRuntime` and `AsyncIterable` bridge helpers with explicit `try`/`catch`/`finally` error normalization and `AbortController` propagation.
- **Rationale**: Keeps a single authoritative execution engine (no duplicated logic between Promise and Effect APIs) while strictly guaranteeing zero Effect types (`Effect`, `Stream`, `Layer`, `Exit`, `Cause`, `Context`) appear in any exported type signature of `@openagent/ai`. Using `AI.make({ fetch?, middleware? })` creates an isolated `ManagedRuntime` per client whose `dispose()` is idempotent, interrupts in-flight fibers, and marks the client disposed so subsequent calls reject immediately with `AIError`.
- **Alternatives Considered**:
  - Maintaining separate Promise and Effect implementations: Violates DRY / single authoritative execution path and risks divergence in option compilation, error normalization, and middleware isolation.
  - Exposing Effect types in `.d.ts` and casting at runtime: Fails `SC-001` and Constitution Principle II (zero Effect types leaked).

## 3. Canonical Schema Contracts (`effect/Schema`) & `AIError` Taxonomy

- **Decision**: Define canonical contracts (`LLMRequest`, `GenerationOptions`, `Message`, `Media.Asset`, `Media.Source`, `StreamEvent`, `Usage`, `Finish`, `AIError`) with `effect/Schema`. Model `AIError` as a tagged/serializable error class carrying `details` (a 12-variant discriminated union keyed on `details.kind`), derived `isRetryable`, convenience accessors (`status`, `code`, `retryAfterMs`), `message`, and `reason` (preserving typed reason classes like `UnsupportedOperation`, `InvalidRequest`, `ContentPolicyError`).
- **Rationale**: Matches `docs/TARGET_API.md` (lines 204–275, 1226–1228, 1708) and Constitution Principle II. Having `details.kind` cover all 12 kebab-case literals (`rate-limit`, `quota-exceeded`, `context-overflow`, `payload-too-large`, `invalid-reasoning`, `invalid-request`, `auth`, `content-filter`, `provider`, `timeout`, `network`, `unsupported`) with `isRetryable === true` for `rate-limit`, `provider`, `timeout`, and `network` (`false` for the remaining 8) ensures consistent retry semantics across both surfaces and future sidecar boundaries.
- **Alternatives Considered**:
  - Plain TypeScript interfaces with ad-hoc validators: Violates Constitution Principle II ("schema-first using Effect Schema").
  - Separate error classes without `AIError` normalization: Breaks `error instanceof AIError` narrowing and `details.kind` switching.

## 4. `Secret` Credential Wrapper & Lazy Resolution

- **Decision**: Implement `Secret` as a lightweight opaque/branded wrapper holding the raw string in a private/closure-scoped store (or WeakMap) that overrides `toString()`, `toJSON()`, and `[Symbol.for("nodejs.util.inspect.custom")]` to always return `"<redacted>"`, exposing raw contents exclusively via `Secret.value(secret)`. Store provider auth descriptors as data (`Provider.apiKey(env, opts)` or `apiKey: false`) and resolve `process.env` / request overrides lazily only when compiling/sending a request.
- **Rationale**: A `WeakMap<Secret, string>` (or private `#value` field) guarantees `JSON.stringify`, template interpolation, `String(secret)`, `Object.keys`, `Object.entries`, and `console.log` cannot accidentally serialize or inspect the raw credential, while `Provider.make` remains side-effect-free at construction time (`docs/TARGET_API.md` lines 72–76, 1861).
- **Alternatives Considered**:
  - Plain object `{ value: string }` with custom `toJSON`: Vulnerable to `Object.entries` / spread / error dump leaks.
  - Eager env reading during `Provider.make`: Violates lazy request-time resolution invariant.

## 5. `RequestExecutor` & Origin-Isolated Middleware

- **Decision**: Expose `RequestExecutor` from `@openagent/ai/internal` (`Service`, `fetchLayer`, `middleware`, `withMiddleware`) backed by `@effect/platform` `HttpClient` / `HttpClientRequest` (wrapped around `globalThis.fetch` or a caller-provided `fetch`). Track two middleware layers:
  1. **Executor-wide middleware** (`RequestExecutor.middleware(...)` / `AI.make({ middleware })`) — wraps the base `RequestExecutor` and executes on all HTTP fetches (global logging, telemetry, custom transport).
  2. **Call-scoped middleware** (`RequestExecutor.withMiddleware(...)` / per-call `{ middleware }`) — carried in FiberRef / request execution context and applied to provider requests and **same-origin** provider asset URLs (`asset.middleware`), while strictly **bypassed** for third-party CDN or presigned `Media.url` downloads unless explicitly configured on `Media.url(url, { middleware })`.
- **Rationale**: Matches `docs/TARGET_API.md` lines 335–396 and Clarification Q1. Comparing URL `origin` (`new URL(assetUrl).origin === new URL(providerBaseUrl).origin`) ensures credentials attached by call-scoped middleware (e.g., `Authorization`, `x-user`, `xi-api-key`) never leak to third-party CDNs or S3 presigned URLs, while provider-hosted result URLs preserve the call's download middleware via `asset.middleware`.
- **Alternatives Considered**:
  - Applying all active FiberRef/scoped middleware to `Media.url` fetches: Causes credential leakage to third-party origins.
  - Blocking executor-wide middleware on `Media.url`: Breaks global logging/instrumentation configured via `AI.layerWith` / `AI.make({ middleware })`.

## 6. Option Precedence Layering & Data-Driven Provider/Api Builders

- **Decision**: Implement `compileRequest(request)` as a pure deterministic pipeline layered in exact order:
  1. Portable knobs (`GenerationOptions`: `maxTokens`, `temperature`, `topP`, `topK`, `frequencyPenalty`, `presencePenalty`, `seed`, `stop`)
  2. `affinity` (cache affinity hint)
  3. Model-typed `native` options (scoped/typed by `model.api.metadataKey` / model native schema)
  4. `http` overlays (`headers`, `query`, `body`, `timeout`, `fetch`)
  Validate model kind, modalities, `prompt` vs `messages` exclusivity, `cache` resolution (defaulting to `"auto"`), and capability support **before** invoking `RequestExecutor`, failing fast with `AIError` (`UnsupportedOperation` -> `details.kind: "unsupported"`, `InvalidRequest` -> `details.kind: "invalid-request"`).
  Implement `Provider.make`, `Provider.apiKey`, `Api.make`, and `api.with` returning plain serializable model records (`{ kind, id, provider, api, ... }`) with TypeScript conditional/mapped types exposing only supported kind accessors (`model`, `image`, `video`, `speech`, `transcription`, `decision`, `embedding`) and runtime fail-fast checks.
- **Rationale**: Enforces Constitution Principle II and `docs/TARGET_API.md` lines 1973–2035. Keeping model records plain serializable objects allows effortless cloning via spread (`{ ...model, ... }`) and clean inspection in tests (`compileRequest`, `TestLLM.requests()`).
- **Alternatives Considered**:
  - Class instances with hidden methods on model records: Breaks plain serializability required by spec and `TARGET_API.md` line 1998.

## 7. Lazy Filesystem Loading & Zero UI/Tauri Coupling

- **Decision**: Keep `packages/ai` completely free of `react`, `react-dom`, DOM-only globals (`window`, `document`), and `@tauri-apps/*` imports. Implement `Media.file` / `Media.write` on `@openagent/ai/effect` via `@effect/platform` `FileSystem.FileSystem`, and implement `ai.file` / `ai.write` on `@openagent/ai` via lazy dynamic `await import("node:fs/promises")` wrapped in `try`/`catch`/`finally` with `AIError` normalization.
- **Rationale**: Matches `docs/TARGET_API.md` lines 7–8 & 331–332 and Constitution Principles I, II, & III. Avoids forcing Effect `FileSystem` layer setup on Promise users while preserving Effect platform composability (`NodeFileSystem.layer`) on the Effect surface.
- **Alternatives Considered**:
  - Top-level static `import fs from "node:fs/promises"` in shared code: Couples non-file callers to Node `fs` eagerly at module load.

## 8. Deterministic Testing Harness (`@openagent/ai/testing`) & Echo Protocol

- **Decision**: Implement `TestLLM`, `TestAI`, and `compileRequest` under `@openagent/ai/testing` following `docs/TARGET_API.md` lines 1581–1651:
  - `TestLLM.testLayer({ fallback?, transformRequest? })` provides fresh per-layer `AI.Service` (text operations; media calls fail as unimplemented) and `TestLLM.Test` (`push`, `always`, `serve`, `requests`, `wait`, `gate`), plus response helpers (`text`, `textWithUsage`, `toolCall`, `stop`, `toolCalls`, `complete`, `failAfter`, `hangAfter`). Exhausted queues without fallback defect immediately; `wait(n)` resolves on request arrival; `gate()` returns a scoped gate with `started` count/wait and `release` (auto-releasing on scope close).
  - `TestAI.layer` / `TestAI.make` stubs arbitrary `AI.Service` members with immediate defect on unimplemented members.
  - Include an internal/example Echo `Api.make` protocol (used in integration tests and exportable for verification) to prove the full `compileRequest -> RequestExecutor -> Api.make -> StreamEvent/AIError` pipeline offline with mock `fetch`.
  - Add compile-time `tsd` / `expectTypeOf` / `tsc --noEmit` type-boundary tests ensuring zero Effect types appear anywhere on `@openagent/ai` root exports.
- **Rationale**: Satisfies Constitution Principle VI and `SC-001`–`SC-007` completely offline without live provider credentials.
- **Alternatives Considered**:
  - Mocking `globalThis.fetch` globally in every unit test: Lacks request-arrival `wait`, concurrency `gate`, and stream boundary helpers (`failAfter`, `hangAfter`) needed for deterministic testing.
