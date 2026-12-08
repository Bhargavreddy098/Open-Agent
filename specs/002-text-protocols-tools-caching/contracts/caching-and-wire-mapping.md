# Contract: Prompt Caching & Wire Protocol Mapping

## 1. Prompt Caching Rules

### 1.1 Anthropic `Messages`
- Request `cache` defaults to `"auto"`.
- Manual `CacheHint`s (`{ type: "ephemeral", ttl? }`) on `tools[]`, `system[]`, `messages[].content[]` (`TextPart` / `ToolResultPart`) are collected first:
  - If `manualCount > 4`: fail fast pre-flight with `AIError({ details: { kind: "invalid-request", parameter: "cache" } })` (`0` network requests).
- If `cache === "none"`: emit ONLY manual `cache_control` markers; add 0 automatic markers.
- If `cache === "auto"` or `CachePolicy`:
  - Remaining slots = `4 - manualCount`.
  - Apply `{ type: "ephemeral", ...(policy.ttl ? { ttl: policy.ttl } : {}) }` to un-marked candidates in order while `slots > 0`:
    1. Last tool definition (`tools !== false` and `tools.length > 0`)
    2. First system block (`system !== false` and `system.length > 0`)
    3. Last system block (`system !== false` and `system.length > 1`)
    4. Message boundary (`messages !== false`):
       - `"auto"` / omitted: last content block of the final message
       - `"latest-user-message"`: last content block of the latest `"user"` (or tool-result-mapped `"user"`) message
       - `"latest-assistant"`: last content block of the latest `"assistant"` message
       - `{ tail: n }`: last content block of up to the last `n` messages in reverse/tail order while slots remain

### 1.2 OpenAI `Responses` & `ChatCompletions`
- `cache: "auto"` or `"none"`: emits no inline `cache_control` markers.
- `affinity`: lowers to `prompt_cache_key`.
- `cache: { ttl }`:
  - `ttl === "24h"` -> `prompt_cache_retention: "24h"`
  - any other `ttl` -> `prompt_cache_options: { ttl }`

### 1.3 Google `Gemini`
- `cache: "auto"` or `"none"`: emits no inline markers.

## 2. Error Normalization Rules

| Provider / HTTP Signal | `AIError.details.kind` | `isRetryable` | Notes |
|---|---|---|---|
| `401` / `403` / `authentication_error` / `UNAUTHENTICATED` | `"auth"` | `false` | Preserves `status`, `code` |
| `413` / `request_too_large` | `"payload-too-large"` | `false` | Preserves `status`, `code` |
| `429` with quota / `insufficient_quota` | `"quota-exceeded"` | `false` | Preserves `status`, `code`, `retryAfterMs` |
| `429` / `rate_limit_error` / `RESOURCE_EXHAUSTED` | `"rate-limit"` | `true` | Honors `retry-after` header -> `retryAfterMs` |
| Context length / prompt too long | `"context-overflow"` | `false` | Mapped even on `400` / `422` |
| Anthropic ``Invalid `signature` in `thinking` block`` | `"invalid-reasoning"` | `false` | Preserves `status`, `code` |
| Content policy / `refusal` / `SAFETY` | `"content-filter"` | `false` | Preserves `status`, `code` |
| `400` / `422` / `invalid_request_error` / `INVALID_ARGUMENT` | `"invalid-request"` | `false` | Preserves `status`, `code`, `parameter` |
| `5xx` / `overloaded_error` / `INTERNAL` / mid-stream unknown error | `"provider"` | `true` | `status` omitted for mid-stream frames |

## 3. `includeRaw: true` Contract
- When `includeRaw: true` on `stream` / `loop`:
  - Every parsed JSON SSE frame emits `{ type: "raw", data: parsedJson }` **immediately before** any normalized `StreamEvent`(s) derived from that frame.
- When `includeRaw` is `false` or `undefined`: zero `"raw"` events are emitted.
- `ai.generate` ignores `"raw"` frames in its assembled `GenerationResponse`.
