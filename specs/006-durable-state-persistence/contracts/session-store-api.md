# Contract: Session Store API

**Feature**: 006-durable-state-persistence
**Type**: Internal API Contract
**Owner**: `apps/sidecar/src/session-store.ts`

---

## Purpose

Defines the typed interface for session lifecycle management in the sidecar. All HTTP routes must use this interface; desktop UI must never access persistence directly.

---

## API Surface

```typescript
export interface SessionStore {
  /**
   * Opens the SQLite connection and runs migrations.
   * Must be called before any other operations.
   */
  connect(): Promise<void>

  /**
   * Closes the SQLite connection.
   * Called during sidecar shutdown.
   */
  disconnect(): Promise<void>

  /**
   * Creates a new session record.
   * @param id Unique session identifier (uuid)
   * @param metadata Initial session metadata
   * @throws SidecarRequestError 400 if id is invalid
   */
  create(
    id: string,
    metadata: SessionMetadata,
  ): Promise<SessionRecord>

  /**
   * Retrieves a session record by ID.
   * @param id Session identifier
   * @returns Session record or undefined if not found/deleted
   */
  get(id: string): Promise<SessionRecord | undefined>

  /**
   * Updates session state.
   * @param id Session identifier
   * @param state New state
   */
  updateState(
    id: string,
    state: SessionState,
  ): Promise<SessionRecord>

  /**
   * Updates session metadata (non-state fields).
   * @param id Session identifier
   * @param patch Partial metadata to update
   */
  updateMetadata(
    id: string,
    patch: Partial<SessionMetadata>,
  ): Promise<SessionRecord>

  /**
   * Marks session for deletion (hard delete).
   * @param id Session identifier
   */
  delete(sessionId: string): Promise<boolean>

  /**
   * Lists sessions with optional filtering.
   * @param filter Optional filters (state, after, before)
   */
  list(
    filter?: SessionListFilter,
  ): Promise<ReadonlyArray<SessionRecord>>
}

// Types
export type SessionState = 
  | "starting"
  | "active"
  | "paused"
  | "interrupted"
  | "completed"
  | "cancelled"
  | "error"

export interface SessionMetadata {
  readonly providerId: string
  readonly modelId: string
  readonly workspaceId?: string
  readonly title?: string
  readonly tags?: ReadonlyArray<string>
}

export interface SessionRecord {
  readonly id: string
  readonly createdAt: number
  readonly updatedAt: number
  readonly state: SessionState
  readonly metadata: SessionMetadata
  readonly retentionExpiresAt?: number
}

export interface SessionListFilter {
  readonly state?: SessionState
  readonly after?: number  // epoch ms
  readonly before?: number // epoch ms
  readonly limit?: number
  readonly offset?: number
}
```

---

## State Transition Rules

| From | To | Allowed |
|------|-----|---------|
| starting | active | First run or explicit activation |
| active | paused | ✓ (user pause) |
| active | interrupted | ✓ (sidecar crash) |
| active | completed | ✓ (session ended) |
| active | error | ✓ (session error) |
| active | cancelled | ✓ (user cancel) |
| paused | active | ✓ (resume) |
| paused | interrupted | ✓ (sidecar crash) |
| interrupted | active | Explicit session activation |
| interrupted | error | Explicit lifecycle error |

**Forbidden transitions**:
- `completed` → any (terminal)
- `cancelled` → any (terminal)
- `error` → any (terminal)

---

## Error Codes

| Code | HTTP | Condition |
|------|------|-----------|
| SESSION_NOT_FOUND | 404 | Session ID doesn't exist |
| INVALID_SESSION_STATE | 400 | Transition not allowed |
| SESSION_DELETED | 410 | Session was deleted |

---

## Persistence Rules

1. `updatedAt` updated on every mutation
2. `deletedAt` set on hard delete; `get()` returns undefined for deleted sessions
3. `retentionExpiresAt` used for automatic cleanup job
4. No raw credentials stored

---

## Testing Requirements

- T-001: Valid state transitions accept
- T-002: Invalid state transitions reject
- T-003: hard delete prevents read, allows count
- T-004: Metadata partial updates work
- T-005: List filter combinations work correctly