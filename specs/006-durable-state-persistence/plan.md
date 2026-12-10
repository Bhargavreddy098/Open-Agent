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
| AD-007 | SHA-256 for input hash | No hash verification | Accepted |

### State Ownership Rules

| State | Authoritative Owner | Consumers |
|-------|---------------------|-----------|
| Session record | Sidecar `session-store.ts` | Desktop via HTTP, Run store |
| Run record | Sidecar `run-store.ts` | Desktop via HTTP, Event store |
| Checkpoint | Sidecar `checkpoint-store.ts` | Desktop via HTTP |
| Approval | Sidecar `approval-store.ts` | Tool dispatch, Desktop |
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
  recoverInterrupted(sessionId: string): Promise<RunRecoveryResult>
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

1. **Database files**: Adds `sessions.db`, `checkpoints.db`, `events.db` alongside existing JSON files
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
| Architecture | Dependency edge fixture | `bun run architecture:check` |

---

## 5. Non-Goals

1. **No Agent Harness Implementation**: Full orchestration engine is deferred to future foundation
2. **No Automatic Run Resumption**: Tool side effects not re-executed on recovery
3. **No Real-time Collaboration**: Multi-user approval workflows deferred
4. **No External Database**: SQLite is file-based, not client/server
5. **No Desktop UI Changes**: This is backend-only preparation

---

## 6. Next Steps

1. Implement SQLite storage layer with schema migrations
2. Create fixture-based unit tests
3. Extend HTTP API with new routes
4. Add SSE events for state changes
5. Document in architecture-coverage.md