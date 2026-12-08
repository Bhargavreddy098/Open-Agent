# Quickstart & Validation Guide: `@openagent/ai` Core Runtime

**Feature**: `001-core-ai-sdk` | **Date**: 2026-12-07 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/spec.md)

## Prerequisites

- **Bun**: `>= 1.4.5` (verified in workspace: `1.4.5`)
- **Workspace Dependencies**: Installed via `bun install` at repository root (`effect`, `@effect/platform`, `@effect/platform-node`, `typescript`)
- **Offline Requirement**: Zero live provider API keys or external network access required.

## Setup & Verification Commands

Run from repository root:

```powershell
# 1. Install workspace dependencies
bun install

# 2. Strict TypeScript check (includes zero-Effect-leakage type-boundary tests)
bun run typecheck

# 3. Lint & ESM/ES6+ / zero-UI/Tauri boundary checks
bun run lint

# 4. Run full offline deterministic test suite
bun test
```

## Validation Scenarios

1. **Dual-Surface Execution (`@openagent/ai` & `@openagent/ai/effect`)**
   - Validate [root-promise-api.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/contracts/root-promise-api.md) and [effect-api.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/contracts/effect-api.md) against the in-memory echo `Api.make` protocol (`ai.request`, `ai.text`, `ai.generate`, `ai.stream`, `AI.make({ fetch, middleware }).dispose()`).
   - **Expected Outcome**: Identical output text, `Usage`, `Finish`, and `StreamEvent` sequences on both surfaces; zero Effect types in `@openagent/ai` public `.d.ts` signatures; `dispose()` cancels active requests and rejects post-disposal calls with `AIError`.

2. **Schema Contracts & 12-Kind `AIError` Normalization**
   - Validate [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/data-model.md) Effect Schema round-trips for `LLMRequest` (`cache: "auto"` default, rejecting `prompt` + `messages`), `Message`, `Media.Asset`/`Media.Source`, `StreamEvent`, `Usage`, `Finish`, and all 12 `AIError.details.kind` variants.
   - **Expected Outcome**: Valid structures encode/decode cleanly; invalid inputs and all 12 error scenarios normalize to `AIError` with accurate `isRetryable` and metadata (`status`, `code`, `retryAfterMs`, `parameter`, `timeoutMs`, `operation`).

3. **Data-Driven Builders, Option Precedence & Fail-Fast Capabilities**
   - Validate `Provider.make`, `Provider.apiKey`, `Api.make`, `api.with`, and `compileRequest` from [testing-api.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/contracts/testing-api.md).
   - **Expected Outcome**: Models are plain serializable records; unsupported kind accessors (`image`, `video`, `speech`, `transcription`, `decision`, `embedding`) fail fast with `UnsupportedOperation` (`details.kind: "unsupported"`) before network dispatch; options layer strictly `portable -> affinity -> native -> http`.

4. **`Secret` Redaction & Origin-Isolated Middleware**
   - Validate [internal-executor-api.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/001-core-ai-sdk/contracts/internal-executor-api.md) using mock `fetch` transport.
   - **Expected Outcome**: `Secret` prints `"<redacted>"` across `String`, `JSON.stringify`, and `console.log`; `Provider.apiKey` resolves lazily at request time (`apiKey: false` sends no auth header); call-scoped middleware runs on provider-origin requests/URLs and is bypassed on third-party CDN/presigned `Media.url` fetches while executor-wide middleware still runs.

5. **Deterministic Test Harness (`@openagent/ai/testing`)**
   - Validate `TestLLM` (`testLayer`, `push`, `always`, `serve`, `requests`, `wait`, `gate`, `failAfter`, `hangAfter`) and `TestAI` (`layer`, `make`).
   - **Expected Outcome**: Scripted queues, concurrent arrival waits, scoped gates, and mid-stream failure/hang boundaries pass deterministically offline.

6. **Architectural Isolation**
   - Verify `packages/ai` has zero imports of `react`, `react-dom`, DOM-only globals, or `@tauri-apps/*`, and zero `var`, `require`, `any`, or silent `catch {}` blocks.
   - **Expected Outcome**: `bun run typecheck`, `bun run lint`, and `bun test` exit with code `0`.
