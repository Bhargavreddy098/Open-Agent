# ADR-003: Checkpoint Semantics - State Capture Without Auto-Replay

**Status**: Proposed
**Context**: Need run recovery semantics after sidecar restarts
**Date**: 2026-12-10

## Decision

Checkpoints capture state for recovery but do NOT trigger automatic tool replay. Exact resumption and agent graph restoration are deferred to the future harness (Foundation 007+).

## Rationale

1. **Tool Idempotency Risk**: Many tool executions have side effects (file writes, process execution) that cannot be safely replayed
2. **Future Harness Ownership**: The production harness will implement exact resumption semantics
3. **Predictable Recovery**: Current approach provides "save point" semantics rather than "time travel"
4. **User Transparency**: User knows recovery starts from checkpoint, doesn't re-execute tools

## Alternatives Considered

### Auto-Replay with Guards
- Attempt to replay tools after checkpoint
- Add guards like "only if no side effects"
- **Outcome**: Too risky; file writes, network calls, process execution hard to guard

### Exact Resumption
- Save full execution context including tool state
- Resume exactly from interruption
- **Outcome**: Complex, deferred to future harness

## What Checkpoints Capture

1. **Conversation History**: Messages exchanged so far
2. **Current Turn**: Which turn number we're on
3. **Tool Results**: Outputs from completed tools
4. **Token Usage**: Running totals
5. **Metadata**: Any relevant state identifiers

## What Checkpoints DON'T Capture

1. **Non-serializable State**: AbortControllers, streams, active timers
2. **Tool Execution State**: Not replaying side-effecting calls
3. **Client Connections**: SSE connections re-established on recovery

## Recovery Flow

```
Sidecar Restart
    ↓
Run marked "interrupted" in RunStore
    ↓
Latest checkpoint loaded
    ↓
Run state restored from checkpoint
    ↓
Run continues from checkpoint turn
    ↓
User notified: "Resumed from checkpoint"
```

## Consequences

- Recovery is always "re-start from checkpoint" not "resume exact execution"
- Tools already executed are NOT re-executed
- Future harness can implement exact resumption using these checkpoints

## Related

- [FR-003: Checkpoint Infrastructure](../specs/006-durable-state-persistence/spec.md#4-checkpoint-and-recovery-semantics)
- [Contract: Checkpoint Store API](../specs/006-durable-state-persistence/contracts/checkpoint-store-api.md)
- [AI12: Checkpoint and Recovery](../docs/frontend-architecture.md#ai12-checkpoint-and-recovery)