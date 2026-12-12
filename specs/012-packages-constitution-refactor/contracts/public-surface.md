# Public Surface Contract: `@openagent/ai`

**Feature**: 012-packages-constitution-refactor
**Date**: 2026-12-12
**Companion**: [data-model.md](../data-model.md), [research.md](../research.md) (R-01, R-02)

This contract freezes the package's declared entry points and the guarantees each surface makes. The refactor may correct a surface only where Core Principles II, III, or VIII require it (FR-006); research R-02 retains all six entries below.

## Entry points

| Specifier | Entry file | Stability | Declared consumers | Guarantee |
|---|---|---|---|---|
| `@openagent/ai` | `packages/ai/src/index.ts` | stable | `apps/sidecar` | Plain Promise/AsyncIterable API. **Zero Effect types leak**: no `Effect`, `Stream`, `Layer`, or Effect Schema types in signatures or emitted declarations (pinned by `packages/ai/test/types/root-no-effect.test.ts`). |
| `@openagent/ai/effect` | `packages/ai/src/effect.ts` | stable | `apps/sidecar` (declared) | Full Effect/Stream API backed by the `AI` service and `RequestExecutor`; same operations as root, Effect-returning. |
| `@openagent/ai/providers` | `packages/ai/src/providers.ts` | stable | `apps/sidecar` (`provider-manager`, `plugin-registry`, `model-resolver`) | Built-in provider factories (`openai`, `anthropic`, `google`, `openaiCompatible`, `anthropicCompatible`) built via `Provider.make(...)` data composition. |
| `@openagent/ai/apis` | `packages/ai/src/apis.ts` | stable | `apps/sidecar` (declared) | Built-in wire-protocol APIs by name (`ChatCompletions`, `Responses`, `Messages`, `Gemini`, …) built via `Api.make(...)` / `api.with(...)`. |
| `@openagent/ai/testing` | `packages/ai/src/testing.ts` | stable | `apps/sidecar` tests, workspace fixtures | Deterministic harness (`TestLLM`, `TestAI`, `compileRequest`); offline, no live credentials, request compilation redacts secrets. |
| `@openagent/ai/internal` | `packages/ai/src/internal.ts` | advanced-unstable | Package-internal only | Re-exports `RequestExecutor` machinery for advanced composition. **Must never be imported by `apps/sidecar` or `apps/desktop`** (enforced by architecture contracts + lint). |

## Cross-surface rules

1. **Single canonical source (FR-008 / R-01)**: each contract name has one authoritative definition (normally a schema-derived type in `core/`). A root-surface type that is shape-identical re-exports the canonical type; a retained mirror (genuinely Promise-specific input shapes) must carry a compile-time drift test under `packages/ai/test/types/`.
2. **No deep imports**: consumers import specifiers only; `packages/ai/src/...` paths are package-private (Core VIII information hiding).
3. **Desktop isolation**: `apps/desktop` imports no `@openagent/ai` specifier and stores no raw secrets (lint-enforced; unchanged by this feature).
4. **Fail-fast surface behavior**: unsupported operations/options fail during preparation/lowering with normalized `AIError` (`details.kind` discriminated, `isRetryable` present) before any network I/O — preserved exactly (FR-001/FR-006).
5. **Credential safety**: secrets resolve lazily, stay wrapped/redacted in strings, JSON, and logs, and never forward to third-party destinations (FR-001; pinned by existing redaction fixtures).
6. **Surface corrections (FR-006 escape hatch)**: a change to any row above requires a Core II/III/VIII justification recorded in the slice, a drift/boundary test update, and same-effort consumer adaptation in `apps/sidecar` with observable behavior unchanged. Speculative redesign is out of contract.

## Verification hooks for this contract

- `bun run typecheck` (workspace strict TS) + `bun run build:types` in `packages/ai` with the root-no-effect declaration test green.
- Duplicated-type inventory diff (quickstart) showing zero unjustified duplicates at delivery.
- `apps/sidecar` suite green against the refactored surfaces (SC-005).
