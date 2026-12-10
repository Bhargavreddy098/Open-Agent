# Contract: Run Store API

**Feature**: 006-durable-state-persistence
**Type**: Internal API Contract
**Owner**: `apps/sidecar/src/run-store.ts`, `apps/sidecar/src/agent-runtime.ts`

---

## Purpose

Defines the typed interface for run lifecycle and persistence. Collaborates with `AgentRunManager` for in-memory state and `EventStore` for event logging.

---

## API Surface

```typescript
export interface RunStore {
  /**
   * Creates a new run record.
   * Called when run starts streaming.
   */
  create(
    runId: string,
    sessionId: string,
    parameters: RunParameters,
  ): Promise<RunRecord>

  /**
   * Gets run record by ID.
   */
  get(runId: string): Promise<RunRecord | undefined>

  /**
   * Lists runs for a session.
   */
  list(
    sessionId: string,
    filter?: RunListFilter,
  ): Promise<ReadonlyArray<RunRecord>>

  /**
   * Updates run status and/or parameters.
   */
  update(
    runId: string,
    patch: {
      status?: RunStatus
      parameters?: Partial<RunParameters>
    }
  ): Promise<RunRecord>

  /**
   * Marks run as interrupted due to sidecar restart/crash.
   */
  markInterrupted(
    runId: string,
    reason: string,
  ): Promise<RunRecord>

  /**
   * Records run completion with result.
   */
  complete(
    runId: string,
    result: RunResult,
  ): Promise<RunRecord>

  /**
   * Cancels a run and records cancellation.
   */
  cancel(runId: string): Promise<RunRecord>

  /**
   * Recovers an interrupted run from checkpoint.
   * Returns success/failure and checkpoint used.
   */
  recover(
    runId: string,
  ): Promise<RunRecoveryResult>

  /**
   * Lists interrupted runs for a session (for reconciliation).
   */
  listInterrupted(
    sessionId: string,
  ): Promise<ReadonlyArray<RunRecord>>
}

// Types
export type RunStatus = 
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

export interface RunParameters {
  readonly model: string
  readonly provider: string
  readonly messages?: ReadonlyArray<MessageSummary>
  readonly system?: string
  readonly maxTurns?: number
  readonly maxDurationMs?: number
  readonly tools?: ReadonlyArray<string>
  readonly toolChoices?: unknown
}

export interface RunRecord {
  readonly id: string
  readonly sessionId: string
  readonly startedAt?: number
  readonly finishedAt?: number
  readonly status: RunStatus
  readonly parameters: RunParameters
  readonly result?: RunResult
  readonly checkpointVersion: number
}

export interface RunResult {
  readonly message?: { readonly role: "assistant"; readonly content: string }
  readonly usage?: {
    readonly inputTokens?: number
    readonly outputTokens?: number
    readonly totalTokens?: number
  }
  readonly finish?: { readonly reason: string; readonly detail?: string }
  readonly error?: {
    readonly kind: string
    readonly message: string
    readonly isRetryable: boolean
  }
}

export interface RunRecoveryResult {
  readonly recovered: boolean
  readonly checkpointId?: string
  readonly reason?: string
}

export interface RunListFilter {
  readonly status?: RunStatus
  readonly after?: number
  readonly before?: number
  readonly limit?: number
  readonly offset?: number
}

interface MessageSummary {
  readonly role: "user" | "assistant"
  readonly content: string
  readonly timestamp: number
}
```

---

## Integration with AgentRunManager

The `RunStore` and `AgentRunManager` coordinate:

1. **Run Creation**: `AgentRunManager.startRun()` calls `RunStore.create()` and returns the runId
2. **Run Status**: `AgentRunManager` emits events → `EventStore` records them → `RunStore.update()` applies latest status
3. **Interruption**: On sidecar restart, `AgentRunManager` recovers from `RunStore.listInterrupted()`
4. **Completion**: `AgentRunManager` calls `RunStore.complete()` on terminal events

### Synchronization Rules

| In-Memory (AgentRunManager) | Persistent (RunStore) | Sync Method |
|-----------------------------|----------------------|-------------|
| `activeRuns` Map | `status` field | Event-driven |
| `terminalStatuses` Map | `finishedAt`, `result` | Event-driven |
| Run parameters | `parameters` field | Write-on-start |
| Usage/turns | `result` fields | Write-on-finish |

---

## Recovery Semantics

When sidecar restarts:

1. Query `listInterrupted()` for runs in interrupted state
2. For each interrupted run:
   - If checkpoint exists: call `recover()` → returns `RunRecoveryResult`
   - If no checkpoint: mark as `error` with reason "no checkpoint available"
3. SSE event `run-recovery` sent for each attempt
4. Successful recovery: run continues from checkpoint
5. Failed recovery: run marked `error`, user notified

**No automatic tool replay**: After recovery, the run continues with conversation history but does NOT re-execute previous tool calls.

---

## Error Codes

| Code | HTTP | Condition |
|------|------|-----------|
| RUN_NOT_FOUND | 404 | Run ID doesn't exist |
| RUN_NOT_INTERRUPTED | 400 | Run not in interruptible state |
| RUN_NOT_RECOVERABLE | 400 | No valid checkpoint |

---

## Testing Requirements

- T-001: Create + get round-trip
- T-002: Status transition recording
- T-003: Interruption marking and recovery
- T-004: Completion with result
- T-005: List filter combinations
- T-006: Concurrent status updates (lock)
- T-007: Interrupted run reconciliation on restart