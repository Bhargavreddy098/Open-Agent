# ADR 0003 - `@openagent/ai/internal` stays published but is prohibited in applications

**Status**: Accepted (2026-12-10) | **Resolves**: OD-03 | **Feature**: `010-architecture-boundaries`

## Context

`packages/ai/package.json` exports six entries, including `./internal` (`src/internal.ts`: `RequestExecutor`, `makeRequestExecutorLayer`, `withMiddleware`, `withProviderOrigin`). Feature 001 approved that entry and `docs/TARGET_API.md` documents it as an advanced surface. No application currently imports it; `@openagent/ai/effect` is the supported Effect surface.

## Decision

- Keep `./internal` published.
- Classify it `advanced-unstable` in `contracts.json`, with `consumers: ["ai"]` only.
- Mark it unsupported for application code and prohibit it from `sidecar` and `presentation` layers with `DEP-DENY-09`.

## Consequences

- No breaking SDK change; Feature 001's approved contract is preserved.
- Application use fails the gate with an actionable message rather than being discovered at runtime.
- The SDK retains freedom to change the internal entry between minor versions, because no supported consumer depends on it.

## Alternatives rejected

Removing the export (breaking change outside an additive feature, requires an SDK major decision); gating it behind a package condition (any consumer can select the condition, adds configuration without prevention). Analysis and evidence: [research.md](../research.md) R-06.
