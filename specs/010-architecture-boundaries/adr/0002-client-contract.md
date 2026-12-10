# ADR 0002 - The sidecar contract is documented and tested, not generated

**Status**: Accepted (2026-12-10) | **Resolves**: OD-02 | **Feature**: `010-architecture-boundaries`

## Context

`apps/sidecar` has no `exports` field and is an application, not a library. Its only de facto contract is the HTTP/SSE surface plus a 248-line hand-written mirror in `apps/desktop/src/types/sidecar.ts`. A future CLI or harness must be able to consume the runtime without importing sidecar source.

## Decision

1. Record the contract in `docs/architecture/contracts.json` (routes, SSE event names, terminal statuses, error codes, IPC commands, SDK entries).
2. Document it in `contracts/client-transport-contract.md`.
3. Enforce it with `apps/sidecar/test/contract.test.ts` (every documented route reachable; undocumented literal path returns `404`) and `apps/desktop/test/contract-drift.test.ts` (agent event names and terminal statuses match on both sides).

No shared package, no OpenAPI generation, no codegen.

## Consequences

- The contract is versioned and falsifiable at near-zero structural cost.
- Desktop's mirror is explicitly a consumer rendering, not a second authority.
- Adding a route or event is additive (version stays `1`) but requires a contract-test update.
- A second client can be written against the document without touching `apps/sidecar/src/**`.

## Alternatives rejected

Shared `packages/contracts` (new workspace member, forbidden by scope, no second consumer yet); generated schemas (new tooling, describes neither SSE frames nor Tauri IPC); leaving the desktop types as the only contract (hides drift, violates FR-012). Analysis: [research.md](../research.md) R-05, R-07.
