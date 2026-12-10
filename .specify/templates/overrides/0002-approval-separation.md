# ADR-002: Approval Infrastructure Separate from Authorization Policy

**Status**: Proposed
**Context**: Need approval lifecycle for tool execution decisions
**Date**: 2026-12-10

## Decision

Implement approval infrastructure as a separate layer from tool authorization policy (Foundation 005).

## Rationale

1. **Clear Separation of Concerns**:
   - **Authorization Policy**: "Can tool X be used in this session?" (static, config-based)
   - **Approval**: "Has user approved tool Y call with these specific arguments?" (runtime, transient)

2. **Different Lifecycles**:
   - Policy decisions are configuration, approvals are state
   - Policies are checked before tool is even offered
   - Approvals are checked at execution time

3. **Different Storage**:
   - Policy: Can live in `ProviderConnectionRecord` or run parameters
   - Approval: Needs its own durable store with single-use guarantee

4. **Different Consumers**:
   - Policy: `tool-dispatch.ts` `authorizeToolCall()`
   - Approval: `tool-dispatch.ts` approval validation + desktop UI

## Alternatives Considered

### Unified Approach
- Combine approval and policy into single authorization check
- **Pros**: Simpler API surface
- **Cons**: Blurs distinction between policy and runtime state, approval decisions would pollute policy layer
- **Outcome**: Rejected

### Runtime-Only Approval
- Keep approves in memory only
- **Pros**: Simpler storage
- **Cons**: Lost on restart, no audit trail, can't handle interrupted runs
- **Outcome**: Rejected per FR-004 durability requirement

## Trade-offs

- **Two checks per tool call**: Policy check (fast, cached) + approval check (database query)
- **Two APIs**: One for policy, one for approval lifecycle

## Consequences

- Tool dispatch does: policy check → approval check → execution
- Desktop UI can query pending approvals via HTTP API
- Approval decisions stored durably with input hash verification

## Related

- [FR-004: Approval Infrastructure](../specs/006-durable-state-persistence/spec.md#4-approval-infrastructure)
- [Foundation 005: Tool Authorization](../specs/005-swiss-workbench-ui/spec.md#ai08-tools-and-human-approval)
- [Contract: Approval Store API](../specs/006-durable-state-persistence/contracts/approval-store-api.md)