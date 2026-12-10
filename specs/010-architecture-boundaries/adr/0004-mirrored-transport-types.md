# ADR 0004 - Desktop keeps mirrored transport types, protected by a drift test

**Status**: Accepted (2026-12-10) | **Resolves**: OD-04 | **Feature**: `010-architecture-boundaries`

## Context

`apps/desktop/src/types/sidecar.ts` hand-mirrors sidecar event, provider, and IPC shapes. The duplication is real but small and stable. A shared package would be a new workspace member, which this feature defers, and there is only one consumer today.

## Decision

Keep the mirror. Add `apps/desktop/test/contract-drift.test.ts`, which extracts agent event `type` literals and terminal statuses from `apps/sidecar/src/agent-types.ts` and `apps/desktop/src/types/sidecar.ts` and fails on any set difference. Record the mirror in the ownership registry as one contract with two renderings (sidecar producer, desktop consumer).

## Consequences

- Most drift bugs are caught at test time with no structural change.
- The desktop may keep a permissive `{ type: string }` member for forward compatibility; the drift test compares only documented names and statuses.
- Revisit when a second non-desktop client is approved or a third drift bug appears. Owner: sidecar maintainers.

## Alternatives rejected

Creating `packages/contracts` (new package outside scope, second versioned artifact before a second consumer exists). Analysis: [research.md](../research.md) R-07.
