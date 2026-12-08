# Quickstart Validation Guide: Feature 02 (`002-text-protocols-tools-caching`)

## Prerequisites

- Bun `1.4.5+` installed
- Dependencies installed from repository root: `bun install`
- Zero live API keys required (all verification runs offline against deterministic fixtures and mock `fetch`)

## Verification Commands

Run from repository root (`c:\Users\bharg\OneDrive\Desktop\openagent`):

```powershell
# 1. Strict TypeScript check (strict: true, exactOptionalPropertyTypes, zero any)
bun run typecheck

# 2. Emit declarations and verify zero Effect type leakage on @openagent/ai root
bun run build:types

# 3. Repository lint & architectural boundary checks
bun run lint

# 4. Full offline test suite
bun test
```

## Validation Scenarios

1. **Core Wire Protocols & Providers (`compileRequest` + mock SSE `fetch`)**:
   - Compile and stream `openai().model("gpt-4o-mini")` (`Responses`) and `{ api: "chat-completions" }` (`ChatCompletions`), `anthropic().model("claude-sonnet-4-6")` (`Messages`), `google().model("gemini-2.5-flash")` (`Gemini`), `openaiCompatible({ baseURL }).model(...)`, and `anthropicCompatible({ baseURL }).model(...)`.
   - Verify URL paths, lazy auth headers, 4-stage option precedence, `Messages` default `max_tokens: 4096`, `includeRaw: true` ordering, replay artifacts (signatures / encrypted reasoning / thought signatures), and 12-kind `AIError` normalization.
   - Verify `openaiCompatible()` / `anthropicCompatible()` without `baseURL` fail fast prior to `fetch`.

2. **Tool Loops (`tool()`, `ai.loop`, `ai.collect`)**:
   - Test `tool()` with Effect Schema, duck-typed Standard Schema + Standard JSON Schema, and raw JSON Schema; verify Standard Schema without Standard JSON Schema throws immediately.
   - Test `tools` array vs dictionary normalization, duplicate/mismatched-key pre-flight failure, compile-time + runtime `toolChoice` check, step-1-only forced `toolChoice`, concurrent tool execution with deterministic order `tool-result` emission, invalid JSON argument error feedback, tool exception error feedback, `length` early stop, `until` stop, `AbortSignal` cancellation, and `ai.collect` aggregation on both `@openagent/ai` and `@openagent/ai/effect`.

3. **Structured Output (`ai.object`, `schema`)**:
   - Verify `ai.object`, `ai.generate`, `ai.stream`, and `ai.loop` (standalone and alongside normal tools) convert hidden tool calls cleanly, preserve `AIError.partial` on decode failure or missing hidden call, and skip peer tools on decode failure.

4. **Prompt Caching**:
   - Verify Anthropic `Messages` 4-breakpoint cap across `"auto"`, `"none"`, granular `CachePolicy`, `ttl`, and manual `CacheHint`s (including fail-fast `invalid-request` when >4 manual hints are supplied).
   - Verify OpenAI `prompt_cache_retention: "24h"` vs `prompt_cache_options: { ttl }` and cross-protocol `cacheReadInputTokens` / `cacheWriteInputTokens` normalization.

5. **Root Type Isolation**:
   - Run `packages/ai/test/types/root-no-effect.test.ts` to assert zero `effect` / `@effect/platform` references in `@openagent/ai` emitted declarations including `tool`, `ai.loop`, `ai.collect`, and `ai.object`.
