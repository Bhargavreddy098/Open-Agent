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
   * Identical retries return the stored decision.
   */
  decide(
    decision: ApprovalDecision,
  ): Promise<ApprovalRecord>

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
   * Checks exact binding and expiration without consuming an approval.
   */
  validate(approvalId: string, binding: ApprovalBinding): Promise<boolean>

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

export interface ApprovalBinding {
  readonly workspaceId: string
  readonly runId: string
  readonly sessionId: string
  readonly toolCallId: string
  readonly toolName: string
  readonly inputHash: string
}

export interface ApprovalRequest extends ApprovalBinding {
  readonly sanitizedInput: unknown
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

export interface ApprovalRecord extends ApprovalBinding {
  readonly id: string
  readonly sanitizedInput: unknown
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

Pending requests can become approved, denied, expired or cancelled. Use sidecar time and trusted caller identity. If a pending request is due at decision time, commit expiration and its event, then reject the decision. Approved records are eligible only before the expiry deadline.

## Exact Binding and Future Dispatch

Bind each approval to the workspace, session, run, tool call, tool identity and HMAC-SHA-256 fingerprint of canonical validated arguments before redaction. Persist only the fingerprint and sanitized argument projection. Only pending requests can resolve. Identical decision retries return the stored decision without another event. Conflicting decisions fail. Future dispatch must atomically validate and consume an unexpired approval before execution. Dispatch enforcement, automatic continuation and end-to-end single-use verification are deferred.

## Fingerprint and Sanitization

The sidecar validates arguments against the tool schema and derives the fingerprint itself. Canonical JSON sorts object keys recursively, preserves array order and JSON types, and rejects non-JSON values.

```typescript
const canonical = canonicalizeValidatedJson([workspaceId, sessionId, runId, toolCallId, toolName, validatedArgs])
const inputHash = createHmac("sha256", installationKey).update(canonical).digest("hex")
const sanitizedInput = projectAllowedFields(validatedArgs)
```

The current tool argument projection is empty. The sidecar keeps the installation key outside SQLite and omits the fingerprint from HTTP and SSE responses. No caller may supply a fingerprint or a sanitized projection.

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
- T-006: Exact binding mismatches and concurrent decisions
- T-007: Interrupted run reconciliation
- T-008: Concurrent decision handling (idempotent)