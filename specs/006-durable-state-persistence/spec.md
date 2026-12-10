# Feature 006: Durable State Persistence, Session/Run Lifecycle, Checkpoint Infrastructure, and Approval Event Contracts

**Status**: Draft Specification
**Date**: 2026-12-10
**Foundation**: 006

## Purpose

This foundation prepares the OpenAgent workspace for a future production-grade coding agent harness. It establishes durable state persistence, explicit session and run lifecycle management, checkpoint infrastructure, and approval event contracts.

**Scope**: Prepare for production harness. **Not** implementing the complete agent harness or orchestration engine.

---

## 1. Background and Context

### 1.1 Existing State (from Foundation 001–005)

**Foundation 001 (Core AI SDK)**:
- `@openagent/ai` is a schema-first, UI-agnostic SDK
- Uses Effect Schema with Promise facade and Effect backend
- Provider and API composition via data-driven factories
- Tool definitions with input parsing and execution

**Foundation 002 (Text Protocols, Tools, Caching)**:
- SSE streaming with text delta, tool call, tool result events
- Chat/completion protocol support for OpenAI, Anthropic, Gemini
- Cache policy for prompt caching

**Foundation 003 (Desktop Sidecar Shell)**:
- Bun HTTP/SSE server bound to `127.0.0.1:<dynamic-port>`
- Rust/Tauri v2 shell launches, supervises, and terminates sidecar
- Per-session bearer token authentication
- Origin allowlist enforcement (`tauri://localhost`, `localhost`, `127.0.0.1`)

**Foundation 004 (Provider Lifecycle, Auth)**:
- Provider connection records stored in `SidecarDataStore` (JSON)
- OAuth PKCE and Device Authorization flows via loopback HTTP callback
- Secret vault abstraction for credentials (Rust keychain bridge)

**Foundation 005 (Chat, Auth Hardening)**:
- Chat session hook in `apps/desktop/src/chat-session.ts`
- Agent run SSE events: `run-start`, `turn-start`, `turn-finish`, `tool-result`, `run-finish`
- Tool authorization seam for allow/deny decisions
- No persistent session state across restarts (deferred per AI06)
- No checkpoint/recovery semantics (deferred per AI12)

### 1.2 Gaps Identified

| Area | Current State | Required |
|------|---------------|----------|
| **Persistence** | Provider configs only (JSON) | Sessions, runs, approvals, events (SQLite) |
| **Session Lifecycle** | In-memory React state | Persistent, reconcilable state |
| **Run Lifecycle** | In-memory `AgentRunManager` | Durable state with interruption recovery |
| **Checkpoints** | None | Versioned checkpoints with validation |
| **Approvals** | No durable approval infrastructure | Approval requests/decisions tracked |
| **Events** | SSE only, no storage | Durable event log with reconnection |

---

## 2. Functional Requirements

### 2.1 Durable Persistence Scope (FR-001)

The system MUST persist the following data durably:

1. **Conversation History**: Messages, timestamps, roles, content
2. **Session Metadata**: Session ID, creation time, last activity, model/provider selections
3. **Draft State**: Unfinished user drafts
4. **Run Records**: Run ID, status, parameters, duration, turns, usage
5. **Tool Execution Records**: Sanitized tool inputs/outputs, timestamps
6. **Approval Requests**: Request ID, tool call reference, input hash, risk level
7. **Approval Decisions**: Decision, user ID, timestamp, expiration
8. **Lifecycle Events**: All state transitions with timestamps
9. **Versioned Checkpoints**: Snapshot state for recovery

**Forbidden Persistence**:
- Raw credentials, API keys, OAuth tokens
- Live process handles, AbortControllers
- Non-serializable runtime objects

### 2.2 Session and Run Lifecycle (FR-002)

**Session States**: `starting` | `active` | `paused` | `interrupted` | `completed` | `cancelled` | `error`

**Run States**: `starting` | `queued` | `running_model` | `running_tools` | `cancelling` | `completed` | `max_turns` | `timeout` | `cancelled` | `error` | `interrupted`

**Permitted Transitions**:

```
Session: starting → active → paused | interrupted | completed | error
paused → active
interrupted → active | error
completed → (terminal)
cancelled → (terminal)
error → (terminal)

Run: starting → queued → running_model → running_tools → running_model | ...
running_model → queued (tool calls)
cancelled / timeout / max_turns / error → (terminal, but stored)
interrupted → active | error (on recovery)
```

### 2.3 Checkpoint Infrastructure (FR-003)

The system MUST provide:

1. **Save**: Create durable checkpoint with version
2. **Load**: Retrieve checkpoint by ID
3. **List**: Enumerate checkpoints for a run
4. **Validate**: Verify checkpoint integrity
5. **Delete**: Remove checkpoint (with cascade)

**Semantics**:
- Checkpoints are immutable once created
- Automatic cleanup of older checkpoints when count exceeds threshold
- NOT automatically replayed (side effects not re-executed)
- Future harness handles exact resumption

### 2.4 Approval Infrastructure (FR-004)

**Approval State Machine**: `pending` | `approved` | `denied` | `expired` | `cancelled`

**Required Properties**:
- `approvalId`: Unique identifier
- `sessionId`, `runId`, `toolCallId`: Context references
- `workspaceId`: Workspace association
- `toolName`, `sanitizedInput`, `inputHash`: Tool context
- `riskLevel`: low | medium | high
- `reason`: Optional justification
- `requestedAt`, `expiresAt`: Timestamps
- `decision`, `decidedBy`, `decidedAt`: Resolution

**Single-Use Guarantee**: Approval decisions apply only to the exact tool call with matching arguments. Modified or unrelated calls require new approval.

### 2.5 Event Contracts (FR-005)

**New SSE Events**:

```typescript
// Session lifecycle
interface SessionStartEvent { type: "session-start", sessionId: string, ... }
interface SessionUpdateEvent { type: "session-update", sessionId: string, state: SessionState, ... }
interface SessionEndEvent { type: "session-end", sessionId: string, terminalState: SessionState, ... }

// Run persistence events
interface RunRecordCreatedEvent { type: "run-record-created", runId: string, sessionId: string, ... }
interface RunRecordUpdatedEvent { type: "run-record-updated", runId: string, partial: Partial<RunRecord>, ... }
interface RunInterruptedEvent { type: "run-interrupted", runId: string, reason: string, ... }
interface RunRecoveryEvent { type: "run-recovery", runId: string, recovered: boolean, ... }

// Approval events
interface ApprovalRequestedEvent { type: "approval-requested", approvalId: string, ... }
interface ApprovalGrantedEvent { type: "approval-granted", approvalId: string, ... }
interface ApprovalDeniedEvent { type: "approval-denied", approvalId: string, ... }

// Checkpoint events
interface CheckpointCreatedEvent { type: "checkpoint-created", checkpointId: string, runId: string, ... }
interface CheckpointErrorEvent { type: "checkpoint-error", error: { code: string; message: string }, ... }
```

### 2.6 HTTP API Extensions (FR-006)

**New Routes**:

```
GET    /v1/sessions                           List sessions
GET    /v1/sessions/:sessionId                Get session details
POST   /v1/sessions                           Create session
DELETE /v1/sessions/:sessionId                Delete session (cascade)

GET    /v1/runs                               List runs (with pagination)
GET    /v1/runs/:runId                        Get run details
POST   /v1/runs/:runId/interrupt                Interrupt a run
POST   /v1/runs/:runId/recover                  Attempt recovery

GET    /v1/sessions/:sessionId/checkpoints    List checkpoints
POST   /v1/sessions/:sessionId/checkpoints    Create checkpoint
GET    /v1/checkpoints/:checkpointId           Load checkpoint
DELETE /v1/checkpoints/:checkpointId           Delete checkpoint

POST   /v1/approvals                          Request approval
GET    /v1/approvals/:approvalId              Get approval status
POST   /v1/approvals/:approvalId/decisions    Record decision
```

---

## 3. Non-Functional Requirements

### NFR-001: Security

- FR-001: Sanitization before persistence
- FR-002: Never store credentials with session state
- NFR-003: Database file permissions restricted to sidecar process owner

### NFR-002: Reliability

- ACID transactions for state transitions
- Idempotent operations (duplicate events handled safely)
- Automatic schema migrations (zero downtime)
- Crash-safe writes (WAL mode)
- Foreign key constraints for referential integrity

### NFR-003: Performance

- Sessions: Query by ID in < 10ms
- Events: Insert new event in < 5ms
- Checkpoints: Save/load in < 100ms (typical)
- Approval: Decision in < 5ms

### NFR-004: Retention

- Default: Sessions retained until explicit deletion
- Optional: Configurable TTL-based cleanup job
- Cascading delete: Session deletion removes related runs, checkpoints, approvals, events

---

## 4. Architecture Decisions

### AD-001: SQLite Backend

**Decision**: Use Bun's native SQLite driver (`bun:sqlite`) for persistence.

**Rationale**:
- No additional dependencies required (Bun built-in)
- ACID transactions with WAL mode
- Type-safe API
- Cross-platform compatibility
- Smaller than PostgreSQL/MySQL for local use

**Alternatives Considered**:
- PostgreSQL: Too heavy for local sidecar
- JSON files: No atomic transactions, no queries
- SQLite via better-sqlite3: External dependency, C bindings

### AD-002: Session/RUN Ownership

**Decision**: Both sessions and runs owned by Sidecar, accessible via HTTP API.

**Rationale**:
- Preserves Core Principle I (sidecar owns AI execution)
- Frontend has no direct persistence access
- Consistent with existing provider configuration pattern

### AD-003: Checkpoint Semantics

**Decision**: Store checkpoints but don't auto-replay tool execution.

**Rationale**:
- Tool side effects (file writes, process execution) may be non-idempotent
- Future harness handles exact resumption semantics
- Current foundation provides "save point" for context

### AD-004: Approval Architecture

**Decision**: Approval infrastructure separate from tool authorization.

**Rationale**:
- Foundation 005: Policy decisions ("can this tool be used?")
- Foundation 006: Lifecycle ("has this tool call been approved?")
- Clear separation of concerns
- Approval is runtime state; policy is configuration

### AD-005: Event Ordering

**Decision**: Events ordered within run; global ordering not guaranteed.

**Rationale**:
- Runs are isolated (AI07 already satisfied)
- Cross-run event ordering not needed for current use cases
- Simpler implementation, good enough for recovery

---

## 5. Data Model

### 5.1 Session Record

```sql
CREATE TABLE sessions (
  id TEXT PRIMARY KEY,           -- uuid
  created_at INTEGER NOT NULL,   -- epoch ms
  updated_at INTEGER NOT NULL,   -- epoch ms
  state TEXT NOT NULL,           -- starting|active|paused|interrupted|completed|cancelled|error
  metadata TEXT,                 -- JSON with provider/model/selections
  retention_expires_at INTEGER,  -- optional TTL
  deleted_at INTEGER             -- soft delete marker
);
```

### 5.2 Run Record

```sql
CREATE TABLE runs (
  id TEXT PRIMARY KEY,           -- uuid
  session_id TEXT NOT NULL REFERENCES sessions(id),
  started_at INTEGER,            -- null until run-start
  finished_at INTEGER,           -- null until terminal
  status TEXT NOT NULL,          -- running_model|running_tools|completed|...|interrupted
  parameters TEXT,               -- JSON with model, messages, tools, limits
  result TEXT,                   -- JSON with final message, usage, finish reason
  FOREIGN KEY(session_id) REFERENCES sessions(id)
);
```

### 5.3 Approval Record

```sql
CREATE TABLE approvals (
  id TEXT PRIMARY KEY,           -- uuid
  run_id TEXT NOT NULL REFERENCES runs(id),
  tool_call_id TEXT NOT NULL,
  session_id TEXT NOT NULL REFERENCES sessions(id),
  tool_name TEXT NOT NULL,
  sanitized_input TEXT NOT NULL,
  input_hash TEXT NOT NULL,      -- SHA-256 for verification
  risk_level TEXT NOT NULL,      -- low|medium|high
  status TEXT NOT NULL,          -- pending|approved|denied|expired|cancelled
  requested_at INTEGER NOT NULL,
  expires_at INTEGER,
  decided_at INTEGER,            -- null if pending/cancelled/expired
  decided_by TEXT,               -- user ID
  decision TEXT,                 -- approved|denied
  reason TEXT                    -- optional justification
);
```

### 5.4 Checkpoint Record

```sql
CREATE TABLE checkpoints (
  id TEXT PRIMARY KEY,           -- uuid
  run_id TEXT NOT NULL REFERENCES runs(id),
  version INTEGER NOT NULL,      -- monotonic per run
  created_at INTEGER NOT NULL,
  state TEXT NOT NULL,           -- JSON snapshot
  UNIQUE(run_id, version)
);
```

### 5.5 Event Log

```sql
CREATE TABLE events (
  id TEXT PRIMARY KEY,           -- uuid or run-specific sequence
  run_id TEXT NOT NULL REFERENCES runs(id),
  session_id TEXT NOT NULL REFERENCES sessions(id),
  type TEXT NOT NULL,
  timestamp INTEGER NOT NULL,
  payload TEXT NOT NULL          -- JSON
);
```

---

## 6. Implementation Plan

### Phase 1: Storage Layer (T001-T004)

1. Create `apps/sidecar/src/session-store.ts` - SQLite abstraction
2. Create `apps/sidecar/src/run-store.ts` - Run persistence
3. Create `apps/sidecar/src/approval-store.ts` - Approval lifecycle
4. Create `apps/sidecar/src/checkpoint-store.ts` - Checkpoint management
5. Create `apps/sidecar/src/event-store.ts` - Event log

### Phase 2: Session and Run Lifecycle (T005-T007)

1. Define state types in `agent-types.ts`
2. Extend `AgentRunManager` for persistent run state
3. Add session management API routes
4. Implement reconciliation logic
5. Add interruption detection and recovery

### Phase 3: API and Transport (T008)

1. Extend HTTP routes for new endpoints
2. Add SSE events for state changes
3. Update `SidecarClient` with new methods
4. Add event query/replay support

### Phase 4: Testing (T009)

1. SQLite fixture-based tests
2. Lifecycle transition tests
3. Recovery and reconciliation tests
4. Approval workflow tests
5. SSE event tests

---

## 7. Traceability

| Requirement | Implementation | Test | Status |
|-------------|---------------|------|--------|
| FR-001 | `storage.ts` | `storage.test.ts` | Pending |
| FR-002 | `agent-types.ts`, `agent-runtime.ts` | `agent.test.ts` | Pending |
| FR-003 | `checkpoint-store.ts` | `checkpoint.test.ts` | Pending |
| FR-004 | `approval-store.ts` | `approval.test.ts` | Pending |
| FR-005 | `event-store.ts`, SSE protocols | `events.test.ts` | Pending |
| FR-006 | HTTP routes | `http.test.ts` | Pending |

---

## 8. Verification Checklist

See `checklists/requirements.md` for the complete verification checklist.

---

## 9. References

- [Frontend Architecture Catalog](../docs/frontend-architecture.md)
- [Architecture Coverage Matrix](../docs/architecture-coverage.md)
- [Sidecar Provider API Contract](../specs/004-provider-lifecycle-auth/contracts/sidecar-provider-api.md)
- [Chat Session Contract](../specs/005-swiss-workbench-ui/contracts/chat-session-contract.md)
- [Sandbox Verification Report](../specs/007-sandbox-remediation/verification-report.md)