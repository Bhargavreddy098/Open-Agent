# Effect v4 (4.2.1) & `@openagent/ai` Reference

Verified against `packages/ai/node_modules/effect/AGENTS.md` and `packages/ai/src/`.

## 1. Effect v4 Service & Error Pattern (Installed `effect@^4.2.1`)

Notice Effect v4 uses `Context.Service` (not v3 `Context.Tag`) and `Schema.TaggedError` / `Effect.fn`:

```typescript
import { Context, Effect, Layer, Schema } from "effect"

export class GatewayProtocolError extends Schema.TaggedError<GatewayProtocolError>()(
  "GatewayProtocolError",
  {
    message: Schema.String,
    status: Schema.optional(Schema.Int),
  },
) {}

export class TokenCounter extends Context.Service<TokenCounter, {
  readonly estimate: (text: string) => Effect.Effect<number, GatewayProtocolError>
}>()("@openagent/ai/TokenCounter") {
  static readonly layer = Layer.succeed(TokenCounter, {
    estimate: Effect.fn("TokenCounter.estimate")(function* (text: string) {
      if (text.length === 0) {
        return 0
      }
      return Math.ceil(text.length / 4)
    }),
  })
}
```

## 2. Consuming `@openagent/ai` from `apps/sidecar`

- **Promise boundary (`.`)**: Use `AI.make()`, `Secret.make(value)`, `client.stream(input, { signal })`, and `bifrost` from `@openagent/ai/providers`.
- **Effect boundary (`./effect`)**: Use `AIServiceTag`, `ai.generate`, `ai.stream` when composing inside Effect programs.
- **Testing boundary (`./testing`)**: Use `TestLLM`, `TestAI`, `echoApi`, and `compileRequest` (which automatically sets `redactSecrets: true`).
- **Forbidden (`DEP-DENY-09`)**: Never import `@openagent/ai/internal` from `apps/sidecar`.

## 3. SSE & Stream Normalization Rules

1. Split chunks may cut mid-UTF-8 sequence or mid-SSE line: always use `TextDecoder("utf-8")` with `{ stream: true }` and buffer until `\n`.
2. Handle both `\r\n` and `\n`, multi-line `data:` concatenation, comment lines (`:`), and `[DONE]` termination.
3. Map HTTP status codes and mid-stream error payloads (`response.failed`, Anthropic `error` events, etc.) to typed `AIError` kinds so `defaultIsRetryable` distinguishes transient `rate-limit`/`timeout`/`network`/`provider` failures from terminal `auth`/`invalid-request`/`content-filter`.
4. Preserve provider-specific reasoning replay tokens (`thoughtSignature` for Gemini, `encrypted_content` for OpenAI Responses, thinking `signature` for Anthropic Messages) across tool-loop turns.
