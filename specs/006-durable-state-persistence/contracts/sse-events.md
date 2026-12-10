# Contract: SSE Event Extensions

**Feature**: 006-durable-state-persistence
**Type**: Transport Contract
**Owner**: `apps/sidecar/src/event-store.ts`, existing SSE module

---

## Purpose

Extends existing HTTP/SSE protocols with session, run, approval, and checkpoint lifecycle events. Maintains compatibility with existing desktop and sidecar communication patterns.

---

## Event Schema Definition

All events extend the base `AgentAugmentedModelEvent`:

```typescript
interface BaseEvent {
  readonly type: string
  readonly runId: string
  readonly sessionId: string
  readonly timestamp: number
  readonly eventId: string  // uuid for dedup
}

interface BaseSessionEvent {
  readonly type: string
  readonly sessionId: string
  readonly timestamp: number
  readonly eventId: string
}

interface BaseApprovalEvent {
  readonly type: string
  readonly approvalId: string
  readonly runId: string
  readonly sessionId: string
  readonly timestamp: number
  readonly eventId: string
}

interface BaseCheckpointEvent {
  readonly type: string
  readonly checkpointId: string
  readonly runId: string
  readonly sessionId: string
  readonly timestamp: number
  readonly eventId: string
}
```

---

## Session Events

### SESSION-START

Emitted when a new session is created.

```typescript
{
  type: "session-start",
  sessionId: string,
  timestamp: number,
  eventId: string,
  metadata: {
    providerId: string,
    modelId: string,
    workspaceId?: string
  }
}
```

### SESSION-UPDATE

Emitted when session metadata or selection changes.

```typescript
{
  type: "session-update",
  sessionId: string,
  timestamp: number,
  eventId: string,
  changes: {
    title?: string,
    workspaceId?: string,
    selectedModel?: string
  }
}
```

### SESSION-STATE-CHANGE

Emitted when session state transitions.

```typescript
{
  type: "session-state-change",
  sessionId: string,
  timestamp: number,
  eventId: string,
  from: SessionState,
  to: SessionState,
  reason?: string
}
```

### SESSION-DELETE

Emitted when session is deleted.

```typescript
{
  type: "session-delete",
  sessionId: string,
  timestamp: number,
  eventId: string
}
```

---

## Run Events

### RUN-RECORD-CREATED

Emitted when run record is created in persistent store.

```typescript
{
  type: "run-record-created",
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  parameters: {
    model: string,
    provider: string,
    maxTurns?: number,
    maxDurationMs?: number,
    tools?: string[]
  }
}
```

### RUN-INTERRUPTED

Emitted when run is interrupted (sidecar restart, crash).

```typescript
{
  type: "run-interrupted",
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  reason: "sidecar_restart" | "crash" | "deployment_update"
}
```

### RUN-RECOVERY-ATTEMPT

Emitted when recovery is attempted.

```typescript
{
  type: "run-recovery-attempt",
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  fromCheckpointId: string
}
```

### RUN-RECOVERED

Emitted when recovery succeeds.

```typescript
{
  type: "run-recovered",
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  fromCheckpointId: string
}
```

### RUN-RECOVERY-FAILED

Emitted when recovery fails.

```typescript
{
  type: "run-recovery-failed",
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  reason: string
}
```

---

## Approval Events

### APPROVAL-REQUESTED

Emitted when tool execution requires human approval.

```typescript
{
  type: "approval-requested",
  approvalId: string,
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  toolName: string,
  riskLevel: "low" | "medium" | "high",
  sanitizedInput: unknown,
  inputHash: string,
  expiresAt?: number
}
```

### APPROVAL-GRANTED

Emitted when approval is granted.

```typescript
{
  type: "approval-granted",
  approvalId: string,
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  decidedBy: string,
  reason?: string
}
```

### APPROVAL-DENIED

Emitted when approval is denied.

```typescript
{
  type: "approval-denied",
  approvalId: string,
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  decidedBy: string,
  reason?: string
}
```

### APPROVAL-EXPIRED

Emitted when approval expires without decision.

```typescript
{
  type: "approval-expired",
  approvalId: string,
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string
}
```

### APPROVAL-CANCELLED

Emitted when approval request is cancelled.

```typescript
{
  type: "approval-cancelled",
  approvalId: string,
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  reason?: string
}
```

---

## Checkpoint Events

### CHECKPOINT-CREATED

Emitted when checkpoint is persisted.

```typescript
{
  type: "checkpoint-created",
  checkpointId: string,
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  version: number
}
```

### CHECKPOINT-ERROR

Emitted when checkpoint creation fails.

```typescript
{
  type: "checkpoint-error",
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  error: {
    code: string
    message: string
    isRetryable: boolean
  }
}
```

---

## Event Ordering Guarantees

| Scope | Ordering | Notes |
|-------|----------|-------|
| Per-run | Total order | `position` field ensures ordering within run |
| Per-session | Causal order | Event order reflects session's timeline |
| Cross-run | No guarantee | Runs are isolated; no cross-run ordering |
| Global | No guarantee | Use eventId for dedup |

---

## Event ID Generation

All events use UUID v4 for global uniqueness:

```typescript
const eventId = crypto.randomUUID()
```

---

## SSE Stream Format

Events are sent as Server-Sent Events:

```
event: session-start
data: {"type":"session-start","sessionId":"...","timestamp":...,"eventId":"...",...}

event: approval-requested
data: {"type":"approval-requested","approvalId":"...","runId":"...","sessionId":"...","toolName":"file-writer",...}
```

---

## Reconnection Handling

When SSE client reconnects:

1. Client provides last event ID received
2. Server can replay events from that point
3. Events are idempotent (same eventId = same event)
4. Client deduplicates by eventId

---

## Event Storage

Events are stored in `events` table:

```sql
CREATE TABLE events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  event_id TEXT NOT NULL UNIQUE,
  run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  session_id TEXT NOT NULL REFERENCES sessions(id),
  type TEXT NOT NULL,
  timestamp INTEGER NOT NULL,
  payload TEXT NOT NULL,  -- JSON, excluding binary fields
  position INTEGER NOT NULL  -- order within run
);

CREATE INDEX idx_events_run_position ON events(run_id, position);
CREATE INDEX idx_events_session ON events(session_id);
CREATE INDEX idx_events_type ON events(type);
CREATE INDEX idx_events_timestamp ON events(timestamp);
```

---

## Testing Requirements

- T-001: Each event type serializes correctly
- T-002: Event ordering preserved within run
- T-003: Event IDs are unique and sortable
- T-004: Reconnection replay works correctly
- T-005: Duplicate events handled idempotently
- T-006: Invalid events rejected cleanly
- T-007: SSE framing correct for all events