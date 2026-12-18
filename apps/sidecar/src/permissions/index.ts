//! Host permission policy and approval gate.
//!
//! Freehand and every tool may request an action; only this module decides
//! whether it runs. Approval integrity is bound to `LifecycleStore`'s
//! HMAC-SHA256 fingerprint over run, tool, canonical arguments and tool
//! version; approvals expire, are consumed exactly once, and scoped rules are
//! exact-action rules with their own expiry. Any missing or failed step is a
//! denial.

import type { AgentToolCapabilityKind } from "../agent/tools.ts"
import { DEFAULT_APPROVAL_VERSION, type LifecycleStore } from "../sessions/store.ts"

/** Version of the tool authorization contract bound into approval HMACs. */
export const TOOL_PERMISSION_VERSION = DEFAULT_APPROVAL_VERSION

/** How long a pending approval stays decision-worthy. */
export const DEFAULT_APPROVAL_TTL_MS = 5 * 60_000

/** How often the gate re-reads the stored approval while it waits. */
export const DEFAULT_APPROVAL_POLL_MS = 50

const MAX_ACTION_PREVIEW_CHARS = 2000

export type PermissionCapabilityKind = AgentToolCapabilityKind

export type ApprovalRiskLevel = "low" | "medium" | "high"
export type PermissionDecision = "allow" | "deny"

export interface PermissionRequest {
  readonly workspaceId: string
  readonly sessionId: string
  readonly runId: string
  readonly toolCallId: string
  readonly toolName: string
  readonly version: number
  readonly capabilityKind: PermissionCapabilityKind
  readonly arguments: unknown
}

export interface PendingApprovalSummary {
  readonly approvalId: string
  readonly runId: string
  readonly toolCallId: string
  readonly toolName: string
  readonly riskLevel: ApprovalRiskLevel
  readonly requestedAt: number
  readonly expiresAt: number
  readonly actionPreview: string
}

export interface PermissionHooks {
  readonly onApprovalRequested?: (approval: PendingApprovalSummary) => void
}

export interface PermissionEngine {
  authorize(
    request: PermissionRequest,
    signal: AbortSignal,
    hooks?: PermissionHooks,
  ): Promise<PermissionDecision>
}

export interface PermissionPolicy {
  /** Only capabilities that execute real actions outside the host need approval. */
  requiresApproval(capability: PermissionCapabilityKind): boolean
  classifyRisk(capability: PermissionCapabilityKind): ApprovalRiskLevel
  describeAction(toolName: string, args: unknown): string
}

const compareKeys = (first: string, second: string): number => {
  if (first < second) return -1
  if (first > second) return 1
  return 0
}

const describeValue = (value: unknown): string => {
  if (value === null || typeof value === "string" || typeof value === "boolean" ||
    (typeof value === "number" && Number.isFinite(value))) return JSON.stringify(value)
  if (Array.isArray(value)) return `[${Array.from(value, describeValue).join(",")}]`
  if (typeof value === "object" && value !== null) {
    const entries = Object.entries(value).sort(([first], [second]) => compareKeys(first, second))
    return `{${entries.map(([key, entry]) => `${JSON.stringify(key)}:${describeValue(entry)}`).join(",")}}`
  }
  return JSON.stringify(String(value))
}

/**
 * Pure policy: capability drives whether approval is required, the risk label
 * and the exact action preview the user sees. No tool name is trusted.
 */
const classifyCapabilityRisk = (capability: PermissionCapabilityKind): ApprovalRiskLevel => {
  switch (capability) {
    case "sandbox":
      return "high"
    case "host-network":
      return "medium"
    case "host-mcp":
      return "high"
    case "host-fixture":
      return "low"
  }
}

export const permissionPolicy: PermissionPolicy = {
  requiresApproval: (capability) => capability === "sandbox" || capability === "host-mcp",
  classifyRisk: classifyCapabilityRisk,
  describeAction: (toolName, args) => {
    const preview = `${toolName} ${describeValue(args)}`
    if (preview.length <= MAX_ACTION_PREVIEW_CHARS) return preview
    return `${preview.slice(0, MAX_ACTION_PREVIEW_CHARS - 1)}…`
  },
}

export interface ApprovalGateOptions {
  readonly store: LifecycleStore
  readonly fingerprintKey: Uint8Array
  readonly approvalTtlMs?: number
  readonly pollIntervalMs?: number
  readonly policy?: PermissionPolicy
  readonly clock?: () => number
}

const waitForPoll = (delayMs: number, signal: AbortSignal): Promise<void> => {
  if (signal.aborted || delayMs <= 0) return Promise.resolve()
  return new Promise((resolve) => {
    let timer: ReturnType<typeof setTimeout> | undefined
    const onAbort = (): void => {
      if (timer !== undefined) clearTimeout(timer)
      resolve()
    }
    signal.addEventListener("abort", onAbort, { once: true })
    timer = setTimeout(() => {
      signal.removeEventListener("abort", onAbort)
      resolve()
    }, delayMs)
  })
}

/**
 * Binds permission decisions to `LifecycleStore` approvals: a request creates
 * a pending HMAC-bound approval, waits for a decision or abort, cancels on
 * abort, and consumes an approval exactly once before allowing execution.
 */
export const createApprovalGate = (options: ApprovalGateOptions): PermissionEngine => {
  const { store, fingerprintKey: key } = options
  const ttlMs = options.approvalTtlMs ?? DEFAULT_APPROVAL_TTL_MS
  const pollIntervalMs = options.pollIntervalMs ?? DEFAULT_APPROVAL_POLL_MS
  const policy = options.policy ?? permissionPolicy
  const clock = options.clock ?? Date.now

  const cancelPending = (approvalId: string): void => {
    const record = store.approval(approvalId, clock())
    if (record?.status !== "pending") return
    try {
      store.decideApproval(approvalId, "cancelled", "system", clock())
    } catch (error: unknown) {
      const message = error instanceof Error ? error.message : String(error)
      console.error(`Approval cancellation failed for ${approvalId}: ${message}`)
    }
  }

  return {
    authorize: async (request, signal, hooks) => {
      if (!policy.requiresApproval(request.capabilityKind)) return "allow"
      if (signal.aborted) return "deny"
      if (store.findApprovalRule({
        workspaceId: request.workspaceId,
        sessionId: request.sessionId,
        toolName: request.toolName,
        version: request.version,
        arguments: request.arguments,
      }, key, clock())) return "allow"

      const binding = {
        workspaceId: request.workspaceId,
        sessionId: request.sessionId,
        runId: request.runId,
        toolCallId: request.toolCallId,
        toolName: request.toolName,
        version: request.version,
      }
      const requestedAt = clock()
      let created: ReturnType<LifecycleStore["requestApproval"]>
      try {
        created = store.requestApproval(
          binding,
          request.arguments,
          key,
          policy.classifyRisk(request.capabilityKind),
          requestedAt + ttlMs,
        )
      } catch (error: unknown) {
        const message = error instanceof Error ? error.message : String(error)
        console.error(`Approval request failed for ${request.toolName}: ${message}`)
        return "deny"
      }

      if (hooks?.onApprovalRequested !== undefined) {
        try {
          hooks.onApprovalRequested({
            approvalId: created.id,
            runId: request.runId,
            toolCallId: request.toolCallId,
            toolName: request.toolName,
            riskLevel: created.riskLevel,
            requestedAt: created.requestedAt,
            expiresAt: created.expiresAt ?? requestedAt + ttlMs,
            actionPreview: policy.describeAction(request.toolName, request.arguments),
          })
        } catch (error: unknown) {
          const message = error instanceof Error ? error.message : String(error)
          console.error(`Approval notification failed for ${created.id}: ${message}`)
        }
      }

      while (true) {
        if (signal.aborted) {
          cancelPending(created.id)
          return "deny"
        }
        const record = store.approval(created.id, clock())
        if (record === null) return "deny"
        if (record.status === "approved") {
          return store.consumeApproval(created.id, binding, request.arguments, key, clock())
            ? "allow"
            : "deny"
        }
        if (record.status !== "pending") return "deny"
        await waitForPoll(pollIntervalMs, signal)
      }
    },
  }
}
