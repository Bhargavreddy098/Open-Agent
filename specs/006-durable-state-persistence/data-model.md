# Feature 006 Data Model

**Date**: 2026-12-10

---

## 1. Core Entities

### 1.1 Session

A session represents a user's interaction context with the agent harness.

```typescript
interface SessionRecord {
  readonly id: string                    // uuid v7 or uuid v4
  readonly createdAt: number            // epoch milliseconds
  readonly updatedAt: number            // epoch milliseconds  
  readonly state: SessionState
  readonly metadata: SessionMetadata
  readonly retentionExpiresAt?: number // optional TTL
}

type SessionState = 
  | "starting"
  | "active"
  | "paused" 
  | "interrupted"
  | "completed"
  | "cancelled"
  | "error"

interface SessionMetadata {
  readonly providerId: string
  readonly modelId: string
  readonly workspaceId?: string
  readonly title?: string
  readonly tags?: ReadonlyArray<string>
}
```

### 1.2 Run

A run represents an individual agent execution within a session.

```typescript
interface RunRecord {
  readonly id: string                    // uuid
  readonly sessionId: string            // FK to Session
  readonly startedAt?: number          // null until run-start
  readonly finishedAt?: number         // null until terminal
  readonly status: RunStatus
  readonly parameters: RunParameters
  readonly result?: RunResult
  readonly checkpointVersion: number   // last checkpoint version
}

type RunStatus = 
  | "starting"
  | "queued"
  | "running_model"
  | "running_tools"
  | "cancelling"
  | "completed"
  | "max_turns"
  | "timeout"
  | "cancelled"
  | "error"
  | "interrupted"

interface RunParameters {
  readonly model: string
  readonly provider: string
  readonly messages?: ReadonlyArray<MessageSummary>
  readonly system?: string
  readonly maxTurns?: number
  readonly maxDurationMs?: number
  readonly tools?: ReadonlyArray<string>
  readonly toolChoices?: unknown
}

interface RunResult {
  readonly message?: {
    readonly role: "assistant"
    readonly content: string
  }
  readonly usage?: {
    readonly inputTokens?: number
    readonly outputTokens?: number
    readonly totalTokens?: number
  }
  readonly finish?: {
    readonly reason: string
    readonly detail?: string
  }
  readonly error?: {
    readonly kind: string
    readonly message: string
    readonly isRetryable: boolean
  }
}

interface MessageSummary {
  readonly role: "user" | "assistant"
  readonly content: string
  readonly timestamp: number
}
```

### 1.3 Approval

An approval represents a user's decision on whether to authorize a tool execution.

```typescript
interface ApprovalRecord {
  readonly id: string                   // uuid
  readonly runId: string                 // FK to Run
  readonly sessionId: string            // FK to Session
  readonly toolCallId: string
  readonly toolName: string
  readonly sanitizedInput: unknown      // redacted input
  readonly inputHash: string            // HMAC-SHA-256 for verification
  readonly riskLevel: "low" | "medium" | "high"
  readonly status: ApprovalStatus
  readonly requestedAt: number
  readonly expiresAt?: number
  readonly decidedAt?: number
  readonly decidedBy?: string
  readonly decision?: "approved" | "denied"
  readonly reason?: string
}

type ApprovalStatus = "pending" | "approved" | "denied" | "expired" | "cancelled"
```

### 1.4 Checkpoint

A checkpoint captures the state of a run at a specific point.

```typescript
interface CheckpointRecord {
  readonly id: string                  // uuid
  readonly runId: string              // FK to Run
  readonly version: number            // monotonic per run
  readonly createdAt: number
  readonly state: CheckpointState
}

interface CheckpointState {
  readonly turn: number
  readonly conversation: ReadonlyArray<MessageSummary>
  readonly toolResults: ReadonlyArray<ToolResultSummary>
  readonly usage?: {
    readonly inputTokens: number
    readonly outputTokens: number
    readonly totalTokens: number
  }
}

interface ToolResultSummary {
  readonly id: string
  readonly name: string
  readonly output?: unknown
  readonly isError: boolean
}
```

### 1.5 Event

An event records a state transition or important occurrence.

```typescript
interface EventRecord {
  readonly id: number                  // auto-increment (within run context)
  readonly eventId: string            // uuid for global uniqueness
  readonly runId: string              // FK to Run
  readonly sessionId: string          // FK to Session
  readonly type: string               // event type
  readonly timestamp: number
  readonly payload: string            // JSON-encoded
  readonly position: number           // order within run
}
```

---

## 2. SQLite Schema

```sql
-- Sessions table
CREATE TABLE sessions (
  id TEXT PRIMARY KEY,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('starting', 'active', 'paused', 'interrupted', 'completed', 'cancelled', 'error')),
  metadata TEXT NOT NULL,  -- JSON
  retention_expires_at INTEGER,
  FOREIGN KEY(metadata) REFERENCES metadata_table(id)
);

CREATE INDEX idx_sessions_state ON sessions(state);
CREATE INDEX idx_sessions_updated ON sessions(updated_at);

-- Runs table  
CREATE TABLE runs (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES sessions(id),
  started_at INTEGER,
  finished_at INTEGER,
  status TEXT NOT NULL CHECK(status IN ('starting', 'queued', 'running_model', 'running_tools', 'cancelling', 'completed', 'max_turns', 'timeout', 'cancelled', 'error', 'interrupted')),
  parameters TEXT NOT NULL,  -- JSON
  result TEXT,               -- JSON
  checkpoint_version INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL DEFAULT (strftime('%s', 'now') * 1000)
);

CREATE INDEX idx_runs_session ON runs(session_id);
CREATE INDEX idx_runs_status ON runs(status);
CREATE INDEX idx_runs_created ON runs(created_at);

-- Approvals table
CREATE TABLE approvals (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL,
  run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  tool_call_id TEXT NOT NULL,
  session_id TEXT NOT NULL REFERENCES sessions(id),
  tool_name TEXT NOT NULL,
  sanitized_input TEXT NOT NULL,
  input_hash TEXT NOT NULL,
  risk_level TEXT NOT NULL CHECK(risk_level IN ('low', 'medium', 'high')),
  status TEXT NOT NULL CHECK(status IN ('pending', 'approved', 'denied', 'expired', 'cancelled')),
  requested_at INTEGER NOT NULL,
  expires_at INTEGER,
  decided_at INTEGER,
  decided_by TEXT,
  decision TEXT CHECK(decision IN ('approved', 'denied')),
  reason TEXT,
  created_at INTEGER NOT NULL DEFAULT (strftime('%s', 'now') * 1000)
);

CREATE INDEX idx_approvals_status ON approvals(status);
CREATE INDEX idx_approvals_run ON approvals(run_id);
CREATE INDEX idx_approvals_requested ON approvals(requested_at);
CREATE INDEX idx_approvals_binding ON approvals(workspace_id, session_id, run_id, tool_call_id, tool_name, input_hash);

-- Checkpoints table
CREATE TABLE checkpoints (
  id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  version INTEGER NOT NULL,
  schema_version INTEGER NOT NULL,
  integrity_digest TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  state TEXT NOT NULL,  -- JSON
  CONSTRAINT unique_run_version UNIQUE(run_id, version)
);

CREATE INDEX idx_checkpoints_run ON checkpoints(run_id);
CREATE INDEX idx_checkpoints_created ON checkpoints(created_at);

-- Events table
CREATE TABLE events (
  position INTEGER PRIMARY KEY AUTOINCREMENT,
  event_id TEXT NOT NULL UNIQUE,
  run_id TEXT REFERENCES runs(id) ON DELETE CASCADE,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  type TEXT NOT NULL,
  timestamp INTEGER NOT NULL,
  payload TEXT NOT NULL
);

CREATE INDEX idx_events_run_position ON events(run_id, position);
CREATE INDEX idx_events_session ON events(session_id);
CREATE INDEX idx_events_type ON events(type);
CREATE INDEX idx_events_timestamp ON events(timestamp);
```

---

## 3. State Diagrams

Session and run transitions are defined in the [session store](contracts/session-store-api.md) and [run store](contracts/run-store-api.md) contracts. Startup reconciles unfinished runs to interrupted. Returning checkpoint context leaves session and run state unchanged.

---

## 4. Lifecycle Events

### 4.1 Session Events

| Event | Trigger | Payload |
|-------|---------|---------|
| `session-start` | Client creates session | `{sessionId, metadata}` |
| `session-state-change` | State transitions | `{sessionId, from, to, reason}` |
| `session-update` | Metadata modified | `{sessionId, changes}` |

### 4.2 Run Events

| Event | Trigger | Payload |
|-------|---------|---------|
| `run-record-created` | Run record created | `{runId, sessionId, parameters}` |
| `run-interrupted` | Unexpected termination | `{runId, reason, timestamp}` |
| `run-recovery-attempt` | Explicit checkpoint context request | `{runId, attemptId, checkpointId?}` |
| `run-recovered` | Validated checkpoint context is available | `{runId, attemptId, checkpointId}` |
| `run-recovery-failed` | Checkpoint context validation failed | `{runId, attemptId, reason}` |
| `run-record-updated` | Run transition committed | `{runId, result}` |

### 4.3 Approval Events

| Event | Trigger | Payload |
|-------|---------|---------|
| `approval-requested` | Tool needs approval | `{approvalId, toolName, inputHash, riskLevel}` |
| `approval-granted` | User approved | `{approvalId, decidedBy, timestamp}` |
| `approval-denied` | User denied | `{approvalId, decidedBy, timestamp, reason}` |
| `approval-expired` | Timeout reached | `{approvalId, timestamp}` |
| `approval-cancelled` | Request withdrawn | `{approvalId, timestamp}` |

### 4.4 Checkpoint Events

| Event | Trigger | Payload |
|-------|---------|---------|
| `checkpoint-created` | Checkpoint saved | `{checkpointId, runId, version}` |
| `checkpoint-error` | Save failed | `{runId, error, reason}` |

---

## 5. Hash Functions

### 5.1 Approval Fingerprint

Use the [approval fingerprint contract](contracts/approval-store-api.md#fingerprint-and-sanitization). A fingerprint can reveal guesses about low-entropy values, so restrict access to it with the rest of the lifecycle data.

---

## 6. Sanitization Rules

### 6.1 Before Persistence

The sidecar saves conversation text and drafts after recognized credential pattern redaction. Tool execution records include identifiers, status, timestamps and empty sanitized input and output projections. Approval arguments are validated and fingerprinted before applying the empty projection. Provider credentials remain in the vault. The SQLite database, WAL, and SHM inherit the protected lifecycle directory's filesystem policy.

---

## 7. Migration Path

### 7.1 From Current State

Current state has NO persistent session/run data. Migration is:

1. Create empty SQLite database with schema
2. No data migration needed
3. Existing JSON provider configs remain

### 7.2 Future Migrations

Version table for schema changes:

```sql
CREATE TABLE schema_version (
  version INTEGER PRIMARY KEY,
  applied_at INTEGER NOT NULL,
  name TEXT NOT NULL
);

INSERT INTO schema_version (version, applied_at, name) 
VALUES (1, strftime('%s', 'now') * 1000, 'initial_session_run_approval_checkpoint');
```