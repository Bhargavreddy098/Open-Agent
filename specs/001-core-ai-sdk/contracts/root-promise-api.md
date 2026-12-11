# Contract: `@openagent/ai` (Promise & AsyncIterable Root Surface)

**Entrypoint**: `@openagent/ai` (`packages/ai/src/index.ts`)  
**Invariant**: Zero Effect types (`Effect`, `Stream`, `Layer`, `Context`, `Cause`, `Exit`, `Scope`) may appear in any exported TypeScript type or runtime error contract.

## 1. Exported Values & Types

- `ai`: Default client instance using `globalThis.fetch`
- `AI`: `{ make(options?: { fetch?: typeof fetch; middleware?: FetchMiddleware }): AIClient }`
- `Message`, `GenerationOptions`, `Media`, `Secret`, `Provider`, `Api`, `StreamEvent`, `Usage`, `Finish`, `AIError`
- Reason error classes: `UnsupportedOperation`, `InvalidRequest`, `ContentPolicyError`
- Type exports: `FetchMiddleware`, `AIClient`, `LLMRequest`, `GenerationResponse`, `ModelRecord`, `AIErrorDetails`

## 2. `AIClient` / `ai` Methods

```ts
export type FetchMiddleware = (
  request: Request,
  next: (request: Request) => Promise<Response>,
) => Promise<Response>

export interface CallOptions {
  readonly signal?: AbortSignal
  readonly middleware?: FetchMiddleware
}

export interface AIClient {
  request<M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M>,
  ): LLMRequest<M>

  text<M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
    options?: CallOptions,
  ): Promise<string>

  generate<M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
    options?: CallOptions,
  ): Promise<GenerationResponse>

  stream<M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
    options?: CallOptions,
  ): AsyncIterable<StreamEvent>

  // Asset helpers (ai.file / ai.write lazy-load node:fs/promises)
  file(path: string, options?: { mediaType?: string }): Promise<MediaAsset>
  write(asset: MediaAsset, path: string): Promise<void>
  bytes(asset: MediaAsset, options?: CallOptions): Promise<Uint8Array>
  base64(asset: MediaAsset, options?: CallOptions): Promise<string>
  dataUrl(asset: MediaAsset, options?: CallOptions): Promise<string>
  chunks(asset: MediaAsset, options?: CallOptions): AsyncIterable<Uint8Array>
  materialize(asset: MediaAsset, options?: CallOptions): Promise<MediaAsset>

  dispose(): Promise<void>
}
```

## 3. Behavioral Guarantees

- **`ai.request`**: Synchronously normalizes `prompt` vs `messages`, `system`, `cache` (defaulting to `"auto"`), and option precedence (`portable -> affinity -> native -> http`). Throws normalized `AIError` (`InvalidRequest` / `UnsupportedOperation`) if both `prompt` and `messages` are provided or model kind is invalid.
- **`ai.text` / `ai.generate` / `ai.stream`**:
  - Implemented using `async`/`await` and `for await...of` with `try`/`catch`/`finally` boundary handling.
  - All Effect failures/defects are caught and normalized into `AIError` (preserving original `cause`).
  - `AbortSignal` aborts underlying fetch/fiber execution immediately and runs `finally` cleanup.
- **`AI.make({ fetch?, middleware? }).dispose()`**:
  - Idempotent: calling `dispose()` multiple times resolves cleanly.
  - Active in-flight calls are interrupted/aborted and reject with `AIError`.
  - Any call invoked after `dispose()` rejects immediately with `AIError` without invoking `fetch`.
- **Middleware Isolation**:
  - `FetchMiddleware` passed to `AI.make({ middleware })` runs on all HTTP fetches (executor-wide).
  - `FetchMiddleware` passed per-call (`{ middleware }`) runs on provider requests and provider same-origin `Media.url` assets, and is strictly bypassed on third-party CDN/presigned `Media.url` downloads unless explicitly set on `Media.url(url, { middleware })`.
- **Lazy Filesystem**: `ai.file` and `ai.write` dynamically `import("node:fs/promises")` on first call, wrapping I/O failures into `AIError`.
