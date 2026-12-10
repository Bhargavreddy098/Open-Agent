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
  readonly deletedAt?: number           // soft delete marker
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
  readonly inputHash: string            // SHA-256 for verification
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
  deleted_at INTEGER,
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
CREATE UNIQUE INDEX idx_approvals_tool_hash ON approvals(tool_call_id, input_hash);

-- Checkpoints table
CREATE TABLE checkpoints (
  id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  version INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  state TEXT NOT NULL,  -- JSON
  CONSTRAINT unique_run_version UNIQUE(run_id, version)
);

CREATE INDEX idx_checkpoints_run ON checkpoints(run_id);
CREATE INDEX idx_checkpoints_created ON checkpoints(created_at);

-- Events table
CREATE TABLE events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  event_id TEXT NOT NULL UNIQUE,
  run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  session_id TEXT NOT NULL REFERENCES sessions(id),
  type TEXT NOT NULL,
  timestamp INTEGER NOT NULL,
  payload TEXT NOT NULL,  -- JSON
  position INTEGER NOT NULL  -- order within run
);

CREATE INDEX idx_events_run_position ON events(run_id, position);
CREATE INDEX idx_events_session ON events(session_id);
CREATE INDEX idx_events_type ON events(type);
CREATE INDEX idx_events_timestamp ON events(timestamp);
```

---

## 3. State Diagrams

### 3.1 Session State Machine

```
starting ──┐
           │ runStarted
           ▼
        active ──────────────┐
       │   │                 │
       │   │ userAction        │ sidecarInterrupted
       │   ▼                   │
       │ paused ◄──────────────┘
       │   │
       │   │ resume, error, timeout
       │   ▼
       │ interrupted
       │   │
       │   │ recoveryAttempt, forceRecovery
       │   ▼
       │  active ────► (continues)
       │
       │ userEnd, maxTurns
       ▼
   completed ◄── error, cancelled
   
(terminal states: completed, cancelled, error)
```

### 3.2 Run State Machine

```
starting
   │
   │ runInitiated
   ▼
 queued ───────────► running_model ───► running_tools ───┐
                                                       │
                                                       │ toolCompleted
                                                       │
                                                       ▼
                                                   queued
                                                   
   │ userCancel
   ▼
cancelling ───► cancelled (terminal)

running_model
   │ modelFinished
   ▼
completed (terminal)

running_model
   │ maxTurnsReached
   ▼
max_turns (terminal)

running_model
   │ timeout
   ▼
timeout (terminal)

running_model / running_tools
   │ sidecarRestart, crash
   ▼
interrupted

interrupted
   │ recoveryAttempt
   ▼
running_model (continues from checkpoint)

running_model / running_tools
   │ error
   ▼
error (terminal)
```

---

## 4. Lifecycle Events

### 4.1 Session Events

| Event | Trigger | Payload |
|-------|---------|---------|
| `session-start` | Client creates session | `{sessionId, metadata}` |
| `session-state-change` | State transitions | `{sessionId, from, to, reason}` |
| `session-update` | Metadata modified | `{sessionId, changes}` |
| `session-delete` | Session deleted | `{sessionId}` |

### 4.2 Run Events

| Event | Trigger | Payload |
|-------|---------|---------|
| `run-started` | Run begins execution | `{runId, sessionId, parameters}` |
| `run-interrupted` | Unexpected termination | `{runId, reason, timestamp}` |
| `run-recovery-attempt` | Recovery started | `{runId, fromCheckpointId}` |
| `run-recovered` | Recovery succeeded | `{runId, fromCheckpointId}` |
| `run-failed-recovery` | Recovery failed | `{runId, reason}` |
| `run-completed` | Run finished normally | `{runId, result}` |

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

### 5.1 Input Hashing (SHA-256)

Used to verify approval decisions against tool inputs:

```typescript
async function hashInput(input: unknown): Promise<string> {
  const normalized = JSON.stringify(input, Object.keys(input).sort())
  const encoder = new TextEncoder()
  const data = encoder.encode(normalized)
  const hash = await crypto.subtle.digest('SHA-256', data)
  return Array.from(new Uint8Array(hash))
    .map(b => b.toString(16).padStart(2, '0'))
    .join('')
}
```

**Security Note**: Hashing is NOT encryption. The hash only verifies the input matches what was approved. The original input is NOT recoverable from the hash.

---

## 6. Sanitization Rules

### 6.1 Before Persistence

All data must be sanitized before storage:

| Field | Sanitization |
|-------|--------------|
| `apiKey`, `secret`, `token` | NEVER stored |
| `password` | NEVER stored |
| OAuth access/refresh tokens | NEVER stored |
| `input` (tool input) | Sanitized via redaction config |
| `content` (messages) | Stored as-is (user content) |

### 6.2 Redaction Configuration

Tool input sanitization is defined by tool type:

```typescript
interface RedactionRule {
  readonly field: string    // path to field
  readonly type: "redact" | "hash" | "remove"
  readonly replacement?: string
}

const DEFAULT_REDACTION_RULES: Record<string, RedactionRule[]> = {
  "file-read": [{ field: "path", type: "hash" }],  // only store hash for approval check
  "file-write": [
    { field: "path", type: "hash" },
    { field: "content", type: "remove" }  // never store file contents
  ],
  "shell-exec": [
    { field: "command", type: "hash" },
    { field: "args", type: "hash" }
  ]
}
```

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