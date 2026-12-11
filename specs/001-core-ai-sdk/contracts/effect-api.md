# Contract: `@openagent/ai/effect` (Effect & Stream Surface)

**Entrypoint**: `@openagent/ai/effect` (`packages/ai/src/effect.ts`)  
**Dependencies**: `effect`, `@effect/platform`, and `@openagent/ai/internal` (`RequestExecutor`)

## 1. Exported Values & Services

- `ai`: Convenience functions delegating to `AI.Service`:
  - `ai.request(input)` -> `LLMRequest` (pure builder / validates synchronous request structure or fails via Effect on `generate`/`stream`)
  - `ai.generate(input)` -> `Effect<GenerationResponse, AIError, AI.Service>`
  - `ai.stream(input)` -> `Stream<StreamEvent, AIError, AI.Service>`
- `AI`:
  - `AI.Service`: `Context.Tag` providing `{ generate, stream, image, video, speech, transcription, decision, embedding }` (unimplemented media groups fail fast with `AIError` `UnsupportedOperation`)
  - `AI.layer`: `Layer.Layer<AI.Service, never, RequestExecutor.Service>` — **MUST** be composed with `Layer.provideMerge` when `RequestExecutor.Service` is also needed downstream (e.g. `Media.write`, `asset.bytes()`).
  - `AI.fetchLayer`: `Layer.Layer<AI.Service | RequestExecutor.Service>` (default `globalThis.fetch` executor + `AI.layer` merged).
  - `AI.layerWith(executor)`: builds `Layer<AI.Service | RequestExecutor.Service>` from a `RequestExecutor` layer/middleware transform.
- `Media`:
  - `Media.bytes(data, mediaType?)`, `Media.base64(data, mediaType?)`, `Media.url(url, { mediaType?, middleware? })`, `Media.ref(provider, id, { mediaType? })`, `Media.fromDataUrl(dataUrl)`
  - `Media.file(path, options?)`: `Effect<Media.Asset, AIError, FileSystem.FileSystem>`
  - `Media.write(asset, path)`: `Effect<void, AIError, FileSystem.FileSystem | RequestExecutor.Service>`
  - `Media.image(...)`: helper validating image asset kinds
- Canonical Effect Schemas & Constructors:
  - `LLMRequest`, `GenerationOptions`, `Message`, `LanguageModel`, `StreamEvent`, `Usage`, `Finish`, `AIError`, `Secret`, `Provider`, `Api`
  - Reason classes: `UnsupportedOperation`, `InvalidRequest`, `ContentPolicyError`

## 2. `Provider.make`, `Provider.apiKey`, `Api.make`, & `api.with`

```ts
// Data-driven API builder (Effect stream variant)
Api.make({
  name: string,
  kind: ModelKind,
  baseURL?: string,
  metadataKey?: string,
  auth?: ProviderAuth | false,
  query?: Record<string, string>,
  options?: Record<string, unknown>,
  stream: (request, model, context: { execute: ... }) => Stream.Stream<StreamEvent, AIError>
})
```

- `api.with({ baseURL?, metadataKey?, query?, auth?, options?, compatibility?, capabilities? })`: returns an immutable specialized copy of the API descriptor.
- `Provider.apiKey(env, { header?, prefix?, authToken? })`: declarative lazy credential descriptor (never reads `process.env` at `Provider.make` time).
- `Provider.make({ id, name?, baseURL?, requireBaseURL?, auth?, metadataKey?, apis })`:
  - Returns a provider factory `(settings?) => ProviderInstance`.
  - `ProviderInstance` exposes only the kind-gated accessors matching `apis` (`model` for `language`, plus `image`, `video`, `speech`, `transcription`, `decision`, `embedding` when configured).
  - Returned models are plain serializable records (`{ kind, id, provider, api, auth?, apiKey?, baseURL?, headers?, body?, native? }`).
  - Calling an unsupported accessor or `{ api: "unknown-or-wrong-kind" }` fails fast before network I/O with `AIError` (`details.kind: "unsupported"`, `reason: UnsupportedOperation`).

## 3. Layer Composition & Capability Discipline

- Pre-request compilation checks `model.kind`, `prompt` vs `messages` exclusivity, option support, and `requireBaseURL` **before** calling `RequestExecutor`.
- `AI.layer` does **not** hide `RequestExecutor.Service`; callers providing `AI.layer` alongside `RequestExecutor` compose via `Layer.provideMerge`.
