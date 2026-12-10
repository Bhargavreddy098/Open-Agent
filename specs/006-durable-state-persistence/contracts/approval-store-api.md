# Contract: Approval Store API

**Feature**: 006-durable-state-persistence
**Type**: Internal API Contract
**Owner**: `apps/sidecar/src/approval-store.ts`

---

## Purpose

Defines the typed interface for approval request and decision management. This is distinct from tool authorization policy (Foundation 005) - approvals are runtime state that must be durable.

---

## API Surface

```typescript
export interface ApprovalStore {
  /**
   * Creates a new approval request.
   * Called when tool execution requires human approval.
   */
  request(
    request: ApprovalRequest,
  ): Promise<ApprovalRecord>

  /**
   * Records an approval decision.
   * Must be idempotent - duplicate decisions ignored.
   */
  decide(
    decision: ApprovalDecision,
  ): Promise<void>

  /**
   * Retrieves approval by ID.
   */
  get(approvalId: string): Promise<ApprovalRecord | undefined>

  /**
   * Lists pending approvals for a run.
   */
  listPending(runId: string): Promise<ReadonlyArray<ApprovalRecord>>

  /**
   * Cancels a pending approval request.
   */
  cancel(approvalId: string): Promise<void>

  /**
   * Checks if an approval is valid for a tool call.
   * Verifies both existence and input hash match.
   */
  validate(
    toolCallId: string,
    inputHash: string,
  ): Promise<boolean>

  /**
   * Reconciles pending approvals after interruption.
   * Marks expired approvals and returns summary.
   */
  reconcile(
    expiredAt: number,
  ): Promise<ApprovalReconciliation>
}

// Types
export type ApprovalStatus = "pending" | "approved" | "denied" | "expired" | "cancelled"

export interface ApprovalRequest {
  readonly runId: string
  readonly sessionId: string
  readonly toolCallId: string
  readonly toolName: string
  readonly sanitizedInput: unknown
  readonly inputHash: string
  readonly riskLevel: "low" | "medium" | "high"
  readonly requestedAt: number
  readonly expiresAt?: number
}

export interface ApprovalDecision {
  readonly approvalId: string
  readonly decision: "approved" | "denied"
  readonly decidedBy: string
  readonly decidedAt: number
  readonly reason?: string
}

export interface ApprovalRecord {
  readonly id: string
  readonly runId: string
  readonly sessionId: string
  readonly toolCallId: string
  readonly toolName: string
  readonly sanitizedInput: unknown
  readonly inputHash: string
  readonly riskLevel: "low" | "medium" | "high"
  readonly status: ApprovalStatus
  readonly requestedAt: number
  readonly expiresAt?: number
  readonly decidedAt?: number
  readonly decidedBy?: string
  readonly decision?: "approved" | "denied"
  readonly reason?: string
  readonly createdAt: number
}

export interface ApprovalReconciliation {
  readonly total: number
  readonly expired: number
  readonly cancelled: number
  readonly stillValid: number
}
```

---

## Approval Lifecycle

```
                    ┌─────────────┐
                    │  pending    │◄─────┐
                    └─────┬───────┘      │
                          │ approved     │
                          ▼              │
                    ┌─────────────┐      │
                    │  approved   │      │
                    └─────────────┘      │
                          │              │
                          │ tool executed│
                          ▼              │
                    ┌─────────────┐      │
                    │   used      │──────┘
                    └─────────────┘      
                          ▲             
                          │ denied       
                    ┌─────┴───────┐     
                    │  denied     │     
                    └─────────────┘     
                          ▲             
                          │ timeout      
                    ┌─────┴───────┐     
                    │  expired    │     
                    └─────────────┘     
                          ▲             
                          │ cancel       
                    ┌─────┴───────┐     
                    │ cancelled   │     
                    └─────────────┘     
```

---

## Single-Use Guarantee

An approval decision applies ONLY when:

1. `approvalId` matches exactly
2. `toolCallId` matches exactly  
3. `inputHash` matches exactly (SHA-256)

**Test Case**: If tool call is modified (even by one character), `inputHash` changes → approval no longer valid → new approval required.

---

## Integration with Tool Dispatch

Tool dispatch checks approval before execution:

```typescript
// In tool-dispatch.ts
const approval = await approvalStore.get(toolCall.approvalId)
if (approval?.status === "approved" && approval.inputHash === inputHash) {
  // execute tool
} else {
  // deny with "approval required" error
}
```

---

## Security Rules

1. **Never store raw inputs**: Only `sanitizedInput` and `inputHash`
2. **Only hashed verification**: `validate()` uses hash comparison, never returns input
3. **Sanitization before request**: Input must be sanitized/redacted before `request()`
4. **Decision immutability**: Once decided, approval record is append-only (no edits)

---

## Input Sanitization

Before calling `approvalStore.request()`:

```typescript
function sanitizeToolInput(
  toolName: string,
  input: unknown,
): { sanitized: unknown; hash: string } {
  // Apply redaction rules
  const sanitized = applyRedactionRules(toolName, input)
  
  // Calculate hash for verification
  const hash = JSON.stringify(sanitized)
  
  return { sanitized, hash }
}
```

Redaction rules:
- `file-read`: Hash path only, no content
- `file-write`: Hash path, remove content
- `shell-exec`: Hash command and args, no output

---

## Error Codes

| Code | HTTP | Condition |
|------|------|-----------|
| APPROVAL_NOT_FOUND | 404 | Approval ID doesn't exist |
| APPROVAL_INVALID | 400 | Input hash mismatch, wrong tool call |
| APPROVAL_EXPIRED | 403 | Approval expired before decision |
| APPROVAL_ALREADY_DECIDED | 409 | Approval already has a decision |

---

## Testing Requirements

- T-001: Approval request creation and retrieval
- T-002: Grant decision recording
- T-003: Deny decision recording
- T-004: Expiration handling
- T-005: Input hash verification
- T-006: Single-use guarantee (modified input rejected)
- T-007: Interrupted run reconciliation
- T-008: Concurrent decision handling (idempotent)