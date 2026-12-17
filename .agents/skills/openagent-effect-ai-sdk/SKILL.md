---
name: openagent-effect-ai-sdk
description: Use when working in packages/ai or consuming @openagent/ai from apps/sidecar. Covers Effect v4 (4.2.1) Context.Service, Layer, Scope, Schema, Stream, typed AIError, Promise interop, protocol compilation, SSE parsing, tool-call fragments, reasoning events, usage accounting, and capability detection.
license: OpenAgent-Internal
---

# OpenAgent Effect v4 & AI SDK (`packages/ai`)

## Scope and Non-Scope

- **In scope:** `@openagent/ai` SDK internals (`packages/ai/src/core/`, `apis/`, `providers/`, `registry/`, `runtime/`, `testing/`) and its public entries (`.`, `./effect`, `./testing`, `./apis`, `./providers`) consumed by `apps/sidecar`.
- **Out of scope:** Bifrost gateway management & virtual keys (`openagent-bifrost-gateway`), sidecar HTTP/SSE routes (`openagent-bun-runtime`), and desktop UI.
- **Installed versions:** `effect@^4.2.1`, `@effect/platform-node@^4.2.1`. **Mandatory:** Before writing Effect code, read `packages/ai/node_modules/effect/AGENTS.md` and verify APIs against `packages/ai/node_modules/effect/src/`. Never use Effect v3 APIs (`Context.Tag`, old `@effect/platform` imports); see `effect-v3-to-v4` if checking legacy references.

## Core Engineering Concepts

1. **Effect v4 primitives:**
   - Define services with `Context.Service<Self, Shape>()(id)` (e.g., `AIServiceTag`, `RequestExecutorTag`).
   - Implement reusable Effect functions with `Effect.fn("name")` (tracing span) or `Effect.fnUntraced` (hot paths/library helpers), and inline composition with `Effect.gen(function* () { ... })`.
   - Use `Effect.acquireRelease` + `Scope` or `Layer` for resource lifecycle; use `Stream.unwrap` / `Stream.async` / `Effect.try` for pull-based streaming and interruption.
   - Define structured errors with `Schema.TaggedError` or `AIError` discriminated `AIErrorDetails` (`rate-limit`, `quota-exceeded`, `context-overflow`, `payload-too-large`, `invalid-reasoning`, `invalid-request`, `auth`, `content-filter`, `provider`, `timeout`, `network`, `unsupported`).
2. **Promise / Effect isolation boundary:**
   - `@openagent/ai` (`.`) exposes a Promise/AsyncIterable API (`runtime/promise-client.ts`) with **zero** Effect types leaking into root callers (`packages/ai/test/types/root-no-effect.test.ts`).
   - `@openagent/ai/effect` (`./effect`) exposes `Effect` and `Stream` APIs (`runtime/effect-client.ts`).
   - `apps/sidecar` may import `.`, `./effect`, `./testing`, `./apis`, `./providers` — **never** `@openagent/ai/internal` (`DEP-DENY-09`).
3. **4-stage compilation & capability fail-fast:**
   - `buildLLMRequest` + `compileRequestInternal` validate required `baseURL` (`requireBaseURL: true`), option precedence (`portable -> affinity -> native -> http`), unsupported model kinds/APIs (`UnsupportedOperation`), and secret redaction (`Secret`) **before** any network I/O.
4. **Protocol & SSE normalization:**
   - Wire adapters (`apis/chat-completions.ts`, `apis/responses.ts`, `apis/messages.ts`, `apis/gemini.ts`) compile canonical `LLMRequest` into wire JSON and parse `parseSSEStream` frames into ordered `StreamEvent`s: `text-start/delta/end`, `reasoning-start/delta/end` (preserving encrypted reasoning / `thoughtSignature` for multi-turn replay), `tool-call` fragments, `usage`, and `finish`.

## Mandatory Architectural Rules

- **Strict UI isolation:** `packages/ai` must never import React, DOM globals (`window`, `document`, `localStorage`), Tauri, or `apps/*` (`DEP-DENY-01`, `DEP-DENY-02`).
- **Secret discipline:** Always wrap API keys and tokens in `Secret.make(...)` (`core/secret.ts`) and read them lazily at the request header boundary via `Secret.value(...)`. Redact secrets in `compileRequest` testing helpers and logs.
- **No `.then()` outside Effect internals:** `scripts/lint.ts` forbids `.then()` chains outside `packages/ai/src/{core,registry,runtime/executor,runtime/ai-service,testing}` and entry files.
- **Tool & structured output invariants:** Preserve tool array/dictionary order, reject duplicate tool names and unknown `toolChoice`, and validate schemas via `core/schema-adapter.ts` (Effect Schema, Standard Schema + Standard JSON Schema, or raw JSON Schema).

See [references/effect-v4-and-ai-sdk.md](references/effect-v4-and-ai-sdk.md) for Effect v4 service/layer/stream patterns and `@openagent/ai` protocol & testing usage.

## Implementation Workflow

1. **Check `packages/ai/node_modules/effect/AGENTS.md`:** Verify exact Effect `4.2.1` module paths and `Context.Service` / `Schema` / `Stream` signatures.
2. **Respect entry stability:** Keep root `.` Promise-only; add Effect-typed exports only to `./effect` or internal modules as governed by `docs/architecture/contracts.json`.
3. **Fail fast pre-network:** Validate capabilities, `baseURL`, headers, and schemas in compilation before `executor` runs `fetch`.
4. **Verify with type & integration tests:** Test with `TestLLM`, `TestAI`, and `echoApi` (`@openagent/ai/testing`), plus `packages/ai/test/types/` (including `root-no-effect.test.ts`).

## Security & Failure Recovery

- Normalize HTTP and mid-stream SSE errors via `normalizeHttpError` / `normalizeProviderHttpError` / `toAIError` with accurate `defaultIsRetryable(kind)`.
- Cancel underlying `AbortController` and `reader.cancel()` on fiber interruption or stream abort.
- Never serialize `Secret` values in `JSON.stringify`, `String()`, template literals, or error messages.

## Production Acceptance Checklist

- [ ] `packages/ai/test/types/root-no-effect.test.ts` and all `packages/ai/test/types/` pass.
- [ ] Protocol unit tests (`protocol-*.test.ts`) verify compilation, secret redaction, SSE chunk splitting, reasoning signatures, tool-call fragments, usage, and error mapping.
- [ ] `bun run --cwd packages/ai build:types` emits clean `.d.ts` files for all 6 exported subpaths.
- [ ] `bun run check:arch`, `bun run lint`, `bun run typecheck`, and `bun test` pass.

## Authoritative References

- [references/effect-v4-and-ai-sdk.md](references/effect-v4-and-ai-sdk.md)
- Installed Effect v4 guide & source: `packages/ai/node_modules/effect/AGENTS.md`, `packages/ai/node_modules/effect/src/`
- AI SDK sources: `packages/ai/src/index.ts`, `packages/ai/src/effect.ts`, `packages/ai/src/runtime/ai-service.ts`, `packages/ai/src/apis/shared/sse.ts`
