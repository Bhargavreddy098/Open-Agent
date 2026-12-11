# Contract: SSE Event Extensions

**Feature**: 006-durable-state-persistence
**Type**: Transport Contract
**Owner**: `apps/sidecar/src/event-store.ts`, existing SSE module

---

## Purpose

Extends existing HTTP/SSE protocols with session, run, approval, and checkpoint lifecycle events. Maintains compatibility with existing desktop and sidecar communication patterns.

---

## Event Schema Definition

Durable lifecycle events use the envelopes below. The existing live agent stream keeps its current event shapes.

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
    providerId?: string,
    modelId?: string,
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
    draftUpdated?: boolean,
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

Hard deletion removes the session stream and its events. Active subscribers close and later requests receive 404.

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

### RUN-RECORD-UPDATED

Emitted for each committed run transition other than creation and interruption. Includes `runId`, `sessionId`, `eventId`, `timestamp`, and the changed status or result summary.

### RUN-INTERRUPTED

Emitted when run is interrupted (sidecar restart, crash).

```typescript
{
  type: "run-interrupted",
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  reason: "sidecar_restart" | "requested"
}
```

### RUN-RECOVERY-ATTEMPT

Records an explicit request for checkpoint context for an interrupted run.

```typescript
{
  type: "run-recovery-attempt",
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  attemptId: string,
  checkpointId?: string
}
```

### RUN-RECOVERED

Records successful validation and availability of checkpoint context. Execution remains interrupted.

```typescript
{
  type: "run-recovered",
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  attemptId: string,
  checkpointId: string
}
```

### RUN-RECOVERY-FAILED

Records the typed checkpoint validation failure. Execution remains interrupted.

```typescript
{
  type: "run-recovery-failed",
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  attemptId: string,
  reason: RecoveryFailureCode
}
```

---

## Approval Events

### APPROVAL-REQUESTED

Emitted when an approval request is committed.

```typescript
{
  type: "approval-requested",
  approvalId: string,
  runId: string,
  sessionId: string,
  timestamp: number,
  eventId: string,
  workspaceId: string,
  toolCallId: string,
  toolName: string,
  riskLevel: "low" | "medium" | "high",
  sanitizedInput: unknown,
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

### CHECKPOINT-DELETED

Records explicit deletion and includes checkpoint, run, session and event IDs and a timestamp.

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
| Per-session | Commit order | Durable position orders events within a session stream |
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
id: <event UUID>
event: session-start
data: {"type":"session-start","sessionId":"...","timestamp":...,"eventId":"...",...}

id: <event UUID>
event: approval-requested
data: {"type":"approval-requested","approvalId":"...","runId":"...","sessionId":"...","toolName":"file-writer",...}
```

---

## Reconnection Handling

Open the authenticated `GET /v1/sessions/:sessionId/events` stream. With no cursor, start at the oldest retained event. A reconnect uses `Last-Event-ID` and resumes strictly after that event within the same session. Return 400 for malformed cursors, 409 for unknown or cross-session cursors, and 404 for deleted sessions. Resolve the event UUID to its database position and read committed rows in increasing position for both replay and live delivery, so a concurrent commit cannot fall into a gap. Clients deduplicate by UUID. Recovery attempt and outcome events are committed together, with the attempt first. Session deletion removes its replay history.

---

## Event Storage

Events are stored in `events` table:

```sql
CREATE TABLE events (
  position INTEGER PRIMARY KEY AUTOINCREMENT,
  event_id TEXT NOT NULL UNIQUE,
  run_id TEXT REFERENCES runs(id) ON DELETE CASCADE,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  type TEXT NOT NULL,
  timestamp INTEGER NOT NULL,
  payload TEXT NOT NULL  -- safe JSON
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
- T-003: Event UUIDs are unique and database positions order replay
- T-004: Reconnection replay works correctly
- T-005: Duplicate events handled idempotently
- T-006: Invalid events rejected cleanly
- T-007: SSE framing correct for all events