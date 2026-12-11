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
   * Returns validated checkpoint context while keeping the run interrupted.
   */
  recover(
    runId: string,
    checkpointId?: string,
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

export type RecoveryFailureCode =
  | "CHECKPOINT_NOT_FOUND"
  | "CHECKPOINT_INVALID"
  | "CHECKPOINT_INCOMPATIBLE"

export type RunRecoveryResult =
  | { readonly recovered: true; readonly attemptId: string; readonly checkpoint: CheckpointRecord }
  | { readonly recovered: false; readonly attemptId: string; readonly reason: RecoveryFailureCode }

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
3. **Interruption**. Reconcile unfinished records during startup before accepting requests.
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

Before serving requests after restart, the sidecar marks unfinished runs interrupted and persists one interruption event per run. An explicit recovery request validates checkpoint ownership, integrity, schema compatibility and revision. Success returns validated checkpoint context for a future caller action. Both outcomes keep the run interrupted. Recovery starts no model execution, tool replay or external side effects.

Eligible requests target an existing interrupted run. Select the named checkpoint or the newest revision if omitted. Missing, corrupt, incompatible and foreign checkpoints return typed failures. Persist an attempt and exactly one outcome in the same transaction, correlated by attempt ID.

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