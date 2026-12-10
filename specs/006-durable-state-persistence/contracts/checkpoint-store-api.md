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
   * Checks version, timestamp, and state serializability.
   */
  validate(checkpointId: string): Promise<boolean>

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

1. **Run start**: Version 1 after first message exchange
2. **Tool execution**: After each tool completes (optional, configurable)
3. **Turn boundaries**: After each assistant turn
4. **Explicit**: Via API call for manual checkpoint

**Not created at**:
- Intermediate text deltas
- Before tool execution (would be stale)

---

## Validation Rules

A checkpoint is valid if:

1. `id` exists in database
2. `version` is positive integer
3. `state.turn` >= 0
4. `state.conversation` is serializable
5. `createdAt` timestamp is reasonable (< 24 hours ago)
6. `runId` references existing run

Invalid checkpoints are:
- Quarantined (not deleted)
- Logged for diagnostics
- Not used for recovery

---

## Recovery Flow

```
1. Sidecar restarts
2. Run marked "interrupted" in RunStore
3. Client queries latest(runId)
4. If exists and valid:
   a. Load checkpoint state
   b. Restore conversation from checkpoint
   c. Set starting turn = checkpoint.turn + 1
   d. SSE event: run-recovery
5. If no valid checkpoint:
   a. Mark run as "error"
   b. Error message: "No valid checkpoint for recovery"
```

**No tool re-execution**: Recovery restores conversation state but does NOT re-run tools. The future harness will determine exact resumption semantics.

---

## Retention Policy

By default, checkpoints are retained until:

1. Associated run is deleted
2. Associated session is deleted (cascade)

Optional cleanup policy:

```typescript
interface RetentionPolicy {
  readonly maxCheckpointsPerRun?: number  // default: null (unlimited)
  readonly maxAgeHours?: number           // default: null
  readonly keepLastN?: number             // keep N most recent per run
}
```

When limit exceeded: oldest checkpoints deleted first.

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