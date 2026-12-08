# Contract: `@openagent/ai/internal` (`RequestExecutor` & Origin Isolation)

**Entrypoint**: `@openagent/ai/internal` (`packages/ai/src/internal.ts`)  
**Role**: Owns transport execution, executor-wide and call-scoped middleware composition, timeouts, and origin-based credential isolation.

## 1. Exported Surface

```ts
export type HttpMiddleware = (
  request: HttpClientRequest.HttpClientRequest,
  next: (request: HttpClientRequest.HttpClientRequest) => Effect.Effect<HttpClientResponse.HttpClientResponse, AIError>,
) => Effect.Effect<HttpClientResponse.HttpClientResponse, AIError>

export namespace RequestExecutor {
  export const Service: Context.Tag<RequestExecutorService, RequestExecutorService>
  export const fetchLayer: Layer.Layer<Service>
  export function makeLayer(fetchImpl?: typeof globalThis.fetch): Layer.Layer<Service>
  export function middleware(mw: HttpMiddleware): Layer.Layer<Service>
  export function withMiddleware(mw: HttpMiddleware): <A, E, R>(effect: Effect.Effect<A, E, R>) => Effect.Effect<A, E, R>
  export function withStreamMiddleware(mw: HttpMiddleware): <A, E, R>(stream: Stream.Stream<A, E, R>) => Stream.Stream<A, E, R>
}
```

*(Note: `withMiddleware` must work smoothly with both `Effect` and `Stream` or expose stream-compatible application as shown in `docs/TARGET_API.md` lines 355–364.)*

## 2. Middleware Execution & Origin Isolation Rules

1. **Executor-Wide Middleware (`RequestExecutor.middleware` / `AI.make({ middleware })`)**:
   - Wraps the base `RequestExecutor` HTTP client.
   - Runs on **all** HTTP fetches executed through the executor (provider calls, provider-origin asset downloads, and third-party `Media.url` downloads).
2. **Call-Scoped Middleware (`RequestExecutor.withMiddleware` / per-call `{ middleware }`)**:
   - Stored in a `FiberRef` / execution context active for the duration of a call (including retries/polls/streams).
   - Applied to:
     - All provider API requests executed within that scope.
     - Provider-origin result `Media.url` assets returned by that call (automatically captured onto `asset.middleware` with the provider's `origin`).
   - **Never applied** to third-party CDN or presigned `Media.url` downloads whose origin differs from the active provider origin and which do not carry explicit `asset.middleware`.
3. **Explicit Asset Middleware (`Media.url(url, { middleware })`)**:
   - When downloading an asset created with explicit `middleware`, that `asset.middleware` runs on the download (wrapped by executor-wide middleware), independent of any unrelated call-scoped middleware.
4. **Error Normalization**:
   - Transport failures (`TypeError`, `ECONNRESET`, DNS errors), HTTP status errors (`401/403`, `400/422`, `413`, `429`, `5xx`), and timeout expirations (`total`, `headers`, `chunk`) map deterministically to `AIError` with the appropriate `details.kind`, `isRetryable`, `status`, `code`, `retryAfterMs`, and `timeoutMs`.
   - Response bodies stream through unread until consumed; `AbortSignal` / Fiber interruption cancels underlying `fetch` cleanly via `AbortController`.
