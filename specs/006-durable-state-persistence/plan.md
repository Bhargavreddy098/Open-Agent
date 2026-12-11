# Feature 006: Plan

**Date**: 2026-12-10

---

## 1. RADIO Analysis

### Requirements

| ID | Requirement |
|----|-------------|
| FR-001 | Durable Persistence Scope |
| FR-002 | Session and Run Lifecycle |
| FR-003 | Checkpoint Infrastructure |
| FR-004 | Approval Infrastructure |
| FR-005 | Event Contracts |
| FR-006 | HTTP API Extensions |
| NFR-001 | Security |
| NFR-002 | Reliability |
| NFR-003 | Performance |
| NFR-004 | Retention |

### Architecture

| ID | Responsibility | Owner |
|----|---------------|-------|
| ARCH-01 | Persistence abstraction layer | `apps/sidecar/src/session-store.ts` |
| ARCH-02 | Session lifecycle state machine | `apps/sidecar/src/session-store.ts` |
| ARCH-03 | Run lifecycle and persistence | `apps/sidecar/src/run-store.ts`, `AgentRunManager` |
| ARCH-04 | Checkpoint creation and management | `apps/sidecar/src/checkpoint-store.ts` |
| ARCH-05 | Approval request lifecycle | `apps/sidecar/src/approval-store.ts` |
| ARCH-06 | Event log storage and querying | `apps/sidecar/src/event-store.ts` |
| ARCH-07 | HTTP API routes | `apps/sidecar/src/session-routes.ts`, `agent-routes.ts` |
| ARCH-08 | SSE event broadcasting | `apps/sidecar/src/event-store.ts`, existing SSE module |

### Data Model

| ID | Entity | State Owner |
|----|--------|-------------|
| DM-01 | Session | Sidecar `session-store.ts` |
| DM-02 | Run | Sidecar `run-store.ts` |
| DM-03 | Checkpoint | Sidecar `checkpoint-store.ts` |
| DM-04 | Approval | Sidecar `approval-store.ts` |
| DM-05 | Event | Sidecar `event-store.ts` |
| DM-06 | SQLite Database | Sidecar (WAL mode) |

### Interface Design

| ID | Interface | Direction |
|----|-----------|-------------|
| IF-01 | HTTP Request → Session Store | Inbound |
| IF-02 | Session Store → HTTP Response | Outbound |
| IF-03 | Event → Event Store | Inbound |
| IF-04 | Event → SSE Stream | Outbound |
| IF-05 | SSE Event → Desktop | Outbound |
| IF-06 | Desktop Request → HTTP API | Inbound |
| IF-07 | HTTP API → Event Store | Inbound |
| IF-08 | HTTP API → Run Store | Inbound |
| IF-09 | HTTP API → Approval Store | Inbound |
| IF-10 | Run Store → Event Store | Outbound |
| IF-11 | Approval Store → Event Store | Outbound |

### Optimizations

| ID | Optimization | Measurement |
|----|--------------|-------------|
| OPT-01 | WAL mode for crash-safe writes | Durability, not performance |
| OPT-02 | Foreign key constraints | Integrity |
| OPT-03 | Indexed queries by run_id, session_id | Query latency < 10ms |
| OPT-04 | Event ordering within run | Correctness |

---

## 2. Design Decisions

### Architecture Decisions Documented

| AD | Decision | Alternatives | Status |
|----|----------|--------------|--------|
| AD-001 | SQLite backend (Bun native) | PostgreSQL, JSON files | Accepted |
| AD-002 | Sidecar owns all persistence | Desktop direct access | Accepted |
| AD-003 | Checkpoints don't auto-replay | Auto-replay with guards | Accepted |
| AD-004 | Approval separate from authorization | Unified | Accepted |
| AD-005 | Events ordered within run only | Global ordering | Accepted |
| AD-006 | Soft delete for sessions | Hard delete | Accepted |
| AD-007 | HMAC-SHA-256 using an owner-restricted installation key outside SQLite | Unkeyed fingerprint | Accepted |

### State Ownership Rules

| State | Authoritative Owner | Consumers |
|-------|---------------------|-----------|
| Session record | Sidecar `session-store.ts` | Desktop via HTTP, Run store |
| Run record | Sidecar `run-store.ts` | Desktop via HTTP, Event store |
| Checkpoint | Sidecar `checkpoint-store.ts` | Desktop via HTTP |
| Approval | Sidecar `approval-store.ts` | Authenticated API, future tool dispatch |
| Event log | Sidecar `event-store.ts` | Desktop SSE, Recovery |

### Component Contracts

#### Session Store API

```typescript
interface SessionStore {
  connect(): Promise<void>
  disconnect(): Promise<void>
  create(sessionId: string, metadata: unknown): Promise<void>
  get(sessionId: string): Promise<SessionRecord | undefined>
  updateState(sessionId: string, state: SessionState): Promise<void>
  list(sessionFilter?: { state?: SessionState }): Promise<ReadonlyArray<SessionRecord>>
  delete(sessionId: string): Promise<boolean>
  listCheckpoints(sessionId: string): Promise<ReadonlyArray<CheckpointRecord>>
}
```

#### Run Store API

```typescript
interface RunStore {
  create(runId: string, sessionId: string, params: RunParameters): Promise<void>
  get(runId: string): Promise<RunRecord | undefined>
  update(runId: string, patch: Partial<RunRecord>): Promise<void>
  markInterrupted(runId: string, reason: string): Promise<void>
  list(sessionId: string): Promise<ReadonlyArray<RunRecord>>
  recover(runId: string, checkpointId?: string): Promise<RunRecoveryResult>
}
```

#### Approval Store API

```typescript
interface ApprovalStore {
  request(request: ApprovalRequest): Promise<ApprovalRecord>
  decide(decision: ApprovalDecision): Promise<void>
  get(approvalId: string): Promise<ApprovalRecord | undefined>
  listPending(runId: string): Promise<ReadonlyArray<ApprovalRecord>>
  cancel(approvalId: string): Promise<void>
}
```

---

## 3. Visual Deviation Register

This feature modifies:

1. **Database files**. One lifecycle SQLite database and its WAL files alongside existing provider and plugin JSON files.
2. **Database permissions**: Restricts file access to sidecar process owner only

No visual UI changes in `apps/desktop` as this is a backend-only foundation.

---

## 4. Runtime Verification Plan

| Gate | Verification Method | Command |
|------|---------------------|---------|
| Typecheck | TypeScript strict null checks | `bun run --cwd apps/sidecar typecheck` |
| Lint | ESLint with constitutional rules | `bun run lint` |
| Unit Tests | Jest-style fixture tests | `bun run --cwd apps/sidecar test` |
| Integration | Sidecar restart persistence | Manual + automated test |
| Architecture | Dependency edge fixture | Repository architecture gate and fixtures |

---

## 5. Non-Goals

1. **No Agent Harness Implementation**: Full orchestration engine is deferred to future foundation
2. **Checkpoint context only**. Recovery leaves execution interrupted.
3. **No Real-time Collaboration**: Multi-user approval workflows deferred
4. **No External Database**: SQLite is file-based, not client/server
5. **No Desktop UI Changes**: This is backend-only preparation

---

## 6. Implementation Design

Use one sidecar-owned Bun SQLite database for lifecycle records and events. Apply versioned migrations before serving requests. Enable WAL and foreign keys, and commit state and events atomically. Keep existing provider and plugin JSON persistence.

Before serving requests after restart, the sidecar marks unfinished runs interrupted and persists one interruption event per run. An explicit recovery request validates checkpoint ownership, integrity, schema compatibility and revision. Success returns validated checkpoint context for a future caller action. Both outcomes keep the run interrupted. Recovery starts no model execution, tool replay or external side effects.

Bind each approval to the workspace, session, run, tool call, tool identity and HMAC-SHA-256 fingerprint of canonical validated arguments before redaction. Persist only the fingerprint and sanitized argument projection. Only pending requests can resolve. Identical decision retries return the stored decision without another event. Conflicting decisions fail. Future dispatch must atomically validate and consume an unexpired approval before execution. Dispatch enforcement, automatic continuation and end-to-end single-use verification are deferred.

Use the existing authenticated sidecar router and SSE framing. Legacy run-start requests receive a sidecar-created session when they omit a session ID. Validate supplied session IDs before starting any execution. Preserve Foundation 005 authorization and sandboxing. AgentRunManager remains the execution owner and writes through the lifecycle store at existing run boundaries. Persist a run before execution starts. An explicit interrupt uses the existing cancellation machinery and records interruption before returning success. Startup reconciliation handles whichever nonterminal phase was last committed. Persist allowlisted run data and redacted tool summaries. Use one session-scoped lifecycle stream with durable cursors and replay. Preserve existing live agent streaming.

Write failing Bun tests first for migration and restart, atomic transitions, invalid checkpoints, exact argument binding, expiration and concurrent decisions, and ordered replay. Run sidecar regression tests, typecheck, lint and architecture checks. Record the command results and actual authenticated sidecar restart evidence in the verification report and matrix.

### Storage, deletion, and cursors

Use an owner-restricted lifecycle directory for the database and its WAL/SHM files. Keep a separate random HMAC key file in that directory. A database-only disclosure does not provide the key for guessing low-entropy arguments. Restrict access to the entire directory. The desktop supervisor remains responsible for a single sidecar per data directory.

Hard-delete sessions and child records atomically. Reject deletion during an unfinished run. Open replay streams close when their session disappears. Omit the cursor for full retained replay, return 400 for malformed IDs, 409 for unknown or foreign IDs under an existing session, and 404 when the session has been deleted. Use the same database cursor for replay and live polling.

Persist text conversation and drafts with credential-pattern redaction. Provider credentials stay at the existing vault boundary. Tool payloads use an empty input and output projection by default, retaining only identifiers, outcome, and timestamps. Keep raw tool payloads and approval fingerprints out of the public lifecycle stream.

## 7. Implementation Sequence

1. Implement SQLite storage layer with schema migrations
2. Create fixture-based unit tests
3. Extend HTTP API with new routes
4. Add SSE events for state changes
5. Document in architecture-coverage.md