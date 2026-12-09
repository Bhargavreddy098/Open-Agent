# SDK Protocol, Streaming & Loop

Verifies that `@openagent/ai` (`packages/ai`) compiles requests fail-fast, normalizes JSON media headers, lowers messages/tools/media across supported protocols, executes `ai.loop()` cleanly with deterministic fixtures, normalizes failures to `AIError`, and preserves zero-Effect root declarations.

## Sub-features

- `sdk-compile-headers` normalizes outbound `Content-Type: application/json` across `compileRequest` and wire `fetch` calls to defeat strict `HTTP 415` endpoints.
- `sdk-protocol-lowering` compiles multi-turn `UserMessage`, `AssistantMessage` (`reasoning` signatures, `tool-call`), `ToolMessage`, and `Media.Asset` across Chat Completions, Responses, Anthropic Messages, and Gemini.
- `sdk-deterministic-harness` drives streaming, tool loops, mid-stream errors, structured output, and abort cleanup offline via `TestLLM`, `TestAI`, and mock `fetch`.
- `sdk-boundary-purity` verifies root `@openagent/ai`, `apis`, and `providers` `.d.ts` outputs leak zero `effect` imports.

## How to get to it (user POV)

- Sidecar or CLI consumers import `AI`, `Message`, `Media`, `ToolDefinition`, `tool`, `Secret`, and `AIError` from `@openagent/ai`.
- Effect consumers import `AI`, `RequestExecutor`, and `AIService` from `@openagent/ai/effect`.
- Test authors import `TestLLM` and `TestAI` from `@openagent/ai/testing`.

## Driving it with Bun Workspace Tests

Preconditions:

- Workspace dependencies installed (`bun install`).
- Working directory is the repository root.

- **Typecheck & emit declarations.** Run `bun run --cwd packages/ai typecheck` and `bun run build:types`. Exit code `0` with zero diagnostics confirms strict TypeScript types and clean `.d.ts` build (`tsconfig.build.json`).
- **Lint package invariants.** Run `bun run lint`. Exit code `0` confirms ESM purity, zero `@opencode/ai`, zero `any`, and Effect isolation rules.
- **Run full offline SDK suite.** Run `bun run --cwd packages/ai test`. Observe all unit, integration, and type-boundary tests pass (`59 pass, 0 fail` at baseline) using `TestLLM`/`TestAI` and mock `fetch`.
- **Target specific HTTP 415 / protocol tests.** Run `bun test packages/ai/test/unit/options-compile.test.ts packages/ai/test/unit/protocol-chat-completions.test.ts`. Observe strict `Content-Type: application/json` and multibyte UTF-8 JSON assertions pass.

## Gotchas

- Always wrap credentials in `Secret` (or let `Provider` read env lazily); raw keys must never appear in `String(compiled)` or `JSON.stringify`.
- Running recorded live cassettes (`*.recorded.test.ts`) is out of scope for offline verification and must not run without explicit credentials.
- When extending the harness later for multi-turn sidecar agent loops, verify `client.stream()` + `client.collect()` directly rather than bypassing wire validation.
