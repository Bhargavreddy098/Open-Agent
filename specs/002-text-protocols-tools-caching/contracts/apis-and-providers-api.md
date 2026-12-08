# Contract: `@openagent/ai/apis` and `@openagent/ai/providers`

## 1. `@openagent/ai/apis` (`packages/ai/src/apis.ts`)

Exports the four core language wire API definitions (each an `ApiDefinition<"language", NativeOpts>` supporting `.with(...)` and compatible with `compileRequest` and both Promise/Effect runtimes):

- `ChatCompletions`:
  - `name`: `"chat-completions"`
  - `kind`: `"language"`
  - `baseURL`: `"https://api.openai.com/v1"`
  - `metadataKey`: `"openai"`
  - `auth`: `Provider.apiKey("OPENAI_API_KEY")`
  - Native options: `ChatCompletionsNativeOptions` (`reasoningEffort`, `parallelToolCalls`, `store`, `serviceTier`, `user`, etc. + open record)

- `Responses`:
  - `name`: `"responses"`
  - `kind`: `"language"`
  - `baseURL`: `"https://api.openai.com/v1"`
  - `metadataKey`: `"openai"`
  - `auth`: `Provider.apiKey("OPENAI_API_KEY")`
  - Native options: `ResponsesNativeOptions` (`reasoningEffort`, `reasoningSummary`, `store`, `previousResponseId`, `conversation`, `include`, `parallelToolCalls`, `serviceTier`, etc. + open record)

- `Messages`:
  - `name`: `"messages"`
  - `kind`: `"language"`
  - `baseURL`: `"https://api.anthropic.com/v1"`
  - `metadataKey`: `"anthropic"`
  - `auth`: `Provider.apiKey("ANTHROPIC_API_KEY", { header: "x-api-key", prefix: "", authToken: true })`
  - Native options: `MessagesNativeOptions` (`thinking`, `effort`, `betas`, `metadata`, etc. + open record)

- `Gemini`:
  - `name`: `"generate-content"`
  - `kind`: `"language"`
  - `baseURL`: `"https://generativelanguage.googleapis.com/v1beta"`
  - `metadataKey`: `"google"`
  - `auth`: `Provider.apiKey(["GEMINI_API_KEY", "GOOGLE_GENERATIVE_AI_API_KEY"], { header: "x-goog-api-key", prefix: "" })`
  - Native options: `GeminiNativeOptions` (`thinkingConfig`, `safetySettings`, `cachedContent`, etc. + open record)

Also exports native option TypeScript interfaces (`ChatCompletionsNativeOptions`, `ResponsesNativeOptions`, `MessagesNativeOptions`, `GeminiNativeOptions`).

## 2. `@openagent/ai/providers` (`packages/ai/src/providers.ts`)

Re-exports `Provider` (and `SettingsOf` type) plus the five core provider factories constructed via `Provider.make` and `api.with`:

- `openai`:
  - `id`: `"openai"`, `baseURL`: `"https://api.openai.com/v1"`
  - `auth`: `Provider.apiKey("OPENAI_API_KEY")`
  - `apis.language`: `[Responses, ChatCompletions]` (`Responses` is default; `.model(id, { api: "chat-completions" })` selects `ChatCompletions`)
- `anthropic`:
  - `id`: `"anthropic"`, `baseURL`: `"https://api.anthropic.com/v1"`
  - `auth`: `Provider.apiKey("ANTHROPIC_API_KEY", { header: "x-api-key", prefix: "", authToken: true })`
  - `apis.language`: `Messages`
- `google`:
  - `id`: `"google"`, `baseURL`: `"https://generativelanguage.googleapis.com/v1beta"`
  - `auth`: `Provider.apiKey(["GEMINI_API_KEY", "GOOGLE_GENERATIVE_AI_API_KEY"], { header: "x-goog-api-key", prefix: "" })`
  - `apis.language`: `Gemini`
- `openaiCompatible`:
  - `id`: `"openai-compatible"`, `requireBaseURL`: `true`
  - `auth`: `Provider.apiKey("OPENAI_COMPATIBLE_API_KEY")` (overridable via `apiKey` or `apiKey: false` or `auth`)
  - `apis.language`: `[ChatCompletions.with({ metadataKey: "openai-compatible" }), Responses.with({ metadataKey: "openai-compatible" })]`
- `anthropicCompatible`:
  - `id`: `"anthropic-compatible"`, `requireBaseURL`: `true`
  - `auth`: `Provider.apiKey("ANTHROPIC_COMPATIBLE_API_KEY", { header: "x-api-key", prefix: "", authToken: true })`
  - `apis.language`: `Messages.with({ metadataKey: "anthropic-compatible" })`

All exported types in `@openagent/ai/apis` and `@openagent/ai/providers` contain zero Effect runtime types (`Effect`, `Stream`, `Layer`, `Schema`).
