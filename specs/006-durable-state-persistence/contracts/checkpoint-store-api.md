# Contract: Checkpoint Store API

**Feature**: 006-durable-state-persistence
**Type**: Internal API Contract
**Owner**: `apps/sidecar/src/checkpoint-store.ts`

---

## Purpose

Defines the typed interface for durable checkpoint storage with versioning, validation, and recovery support. Checkpoints capture run state at safe boundaries for potential recovery.

---

## API Surface

```typescript
export interface CheckpointStore {
  /**
   * Creates a new checkpoint for a run.
   * Version is auto-incremented per run.
   */
  create(
    runId: string,
    state: CheckpointState,
  ): Promise<CheckpointRecord>

  /**
   * Loads a checkpoint by ID.
   */
  load(checkpointId: string): Promise<CheckpointState | undefined>

  /**
   * Lists checkpoints for a run.
   */
  list(runId: string): Promise<ReadonlyArray<CheckpointRecord>>

  /**
   * Validates a checkpoint's integrity.
   * Checks ownership, revision, schema, digest and payload shape.
   */
  validate(checkpointId: string, runId: string): Promise<boolean>

  /**
   * Deletes a checkpoint.
   */
  delete(checkpointId: string): Promise<boolean>

  /**
   * Deletes all checkpoints for a run.
   */
  deleteAll(runId: string): Promise<number>

  /**
   * Gets the latest checkpoint for a run.
   */
  latest(runId: string): Promise<CheckpointRecord | undefined>

  /**
   * Gets checkpoint metadata without full state.
   */
  getMeta(checkpointId: string): Promise<CheckpointMeta | undefined>
}

// Types
export interface CheckpointRecord {
  readonly schemaVersion: number
  readonly id: string
  readonly runId: string
  readonly version: number
  readonly createdAt: number
  readonly state: CheckpointState
}

export interface CheckpointMeta {
  readonly id: string
  readonly runId: string
  readonly version: number
  readonly createdAt: number
}

export interface CheckpointState {
  readonly turn: number
  readonly conversation: ReadonlyArray<MessageSummary>
  readonly toolResults: ReadonlyArray<ToolResultSummary>
  readonly usage?: CheckpointUsage
  readonly metadata?: Record<string, unknown>
}

export interface CheckpointUsage {
  readonly inputTokens: number
  readonly outputTokens: number
  readonly totalTokens: number
}

export interface ToolResultSummary {
  readonly id: string
  readonly name: string
  readonly output?: unknown
  readonly isError: boolean
}

export interface MessageSummary {
  readonly role: "user" | "assistant"
  readonly content: string
  readonly timestamp: number
}
```

---

## Version Semantics

- **Per-run versioning**: Version 1, 2, 3... increments per run
- **Immutable**: Once created, checkpoint is never modified
- **Monotonic**: `version` strictly increases within a run
- **Unique constraint**: `(run_id, version)` is unique

---

## Checkpoint Creation Policy

Checkpoints are created at:

1. **First completed turn**. Version 1 captures the first completed exchange.
2. **Tool execution**. Tool summaries are included at the next turn boundary.
3. **Turn boundaries**: After each assistant turn
4. **Explicit**: Via API call for manual checkpoint

**Not created at**:
- Intermediate text deltas
- Before tool execution (would be stale)

---

## Validation Rules

Verify the requested run and session own the checkpoint. Require a positive revision bounded by the durable run revision counter and validate the decoded payload against its declared supported schema. Compare a SHA-256 digest covering payload bytes and immutable ID, ownership, revision and schema metadata. Allocate from the run counter so deletions never reuse revisions. Keep invalid rows for diagnosis and return a typed failure.

## Recovery Flow

Before serving requests after restart, the sidecar marks unfinished runs interrupted and persists one interruption event per run. An explicit recovery request validates checkpoint ownership, integrity, schema compatibility and revision. Success returns validated checkpoint context for a future caller action. Both outcomes keep the run interrupted. Recovery starts no model execution, tool replay or external side effects.

## Retention Policy

By default, checkpoints are retained until:

1. Associated run is deleted
2. Associated session is deleted (cascade)

Retain the latest 50 revisions per run. Remove older revisions without reusing their revision numbers.

---

## Error Codes

| Code | HTTP | Condition |
|------|------|-----------|
| CHECKPOINT_NOT_FOUND | 404 | Checkpoint ID doesn't exist |
| CHECKPOINT_INVALID | 400 | Validation failed |
| CHECKPOINT_RUN_NOT_FOUND | 404 | Associated run doesn't exist |
| CHECKPOINT_VERSION_EXISTS | 409 | Version already exists (auto-generated) |

---

## Testing Requirements

- T-001: Create + load round-trip
- T-002: Version auto-increment per run
- T-003: Validation of valid checkpoints
- T-004: Validation rejects corrupted checkpoints
- T-005: List returns ordered by version desc
- T-006: Delete removes checkpoint
- T-007: DeleteAll removes all run checkpoints
- T-008: RetentionPolicy cleanup works
- T-009: Recovery flow with valid checkpoint
- T-010: Recovery flow with missing checkpoint