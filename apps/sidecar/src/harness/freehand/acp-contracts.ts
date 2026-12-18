export const MAX_FRAME_BYTES = 16 * 1024 * 1024
export const MAX_PENDING_REQUESTS = 64
export const MAX_QUEUED_WRITE_BYTES = 16 * 1024 * 1024
export const MAX_OPEN_SESSIONS = 64
export const MAX_QUEUED_NOTIFICATIONS = 128
export const MAX_QUEUED_NOTIFICATION_BYTES = 32 * 1024 * 1024
export const STALL_TIMEOUT_MS = 4_000
export const DRAIN_TIMEOUT_MS = 2_000

export const ACP_TIMEOUTS = {
  sessionNewMs: 10_000,
  sessionLoadMs: 30_000,
  sessionPromptMs: 120_000,
  sessionExtensionMs: 10_000,
  stallMs: STALL_TIMEOUT_MS,
  drainMs: DRAIN_TIMEOUT_MS,
} as const

export type AcpErrorCategory =
  | "PARSE_ERROR"
  | "INVALID_FRAME"
  | "FRAME_TOO_LARGE"
  | "OVERLOAD"
  | "PROTOCOL_MISMATCH"
  | "RPC_ERROR"
  | "TIMEOUT"
  | "CANCELLED"
  | "DISCONNECTED"
  | "MODE_VIOLATION"
  | "STATE_CONFLICT"
  | "QUEUE_EXCEEDED"

export class FreehandAcpError extends Error {
  readonly category: AcpErrorCategory
  readonly code?: number

  constructor(
    category: AcpErrorCategory,
    message: string,
    options?: { readonly code?: number; readonly cause?: unknown },
  ) {
    super(message, options?.cause !== undefined ? { cause: options.cause } : undefined)
    this.name = "FreehandAcpError"
    this.category = category
    if (options?.code !== undefined) {
      this.code = options.code
    }
  }
}

export interface AcpInitializeResult {
  readonly protocolVersion: 1
  readonly agentInfo: {
    readonly name: "freehand"
    readonly version: "0.1.5"
  }
  readonly loadSession: true
}

export interface AcpSessionNewResult {
  readonly sessionId: string
}

export type AcpStopReason = "end_turn" | "refusal" | "max_turn_requests" | "max_tokens" | "cancelled"

export interface AcpPromptResult {
  readonly stopReason: AcpStopReason
}

export type AcpPromptBlock =
  | { readonly type: "text"; readonly text: string }
  | { readonly type: "image"; readonly mimeType: string; readonly data: string }

export type AcpConfigureResult = {
  readonly model: string
  readonly applied: Readonly<Record<string, unknown>>
}

export type AcpSteerResult = {
  readonly status: "started" | "queued"
  readonly mode: "steer" | "queue"
  readonly queueId?: string
}

export type AcpQueueWithdrawResult = {
  readonly withdrawn: true
}

export type AcpQueueEditResult = {
  readonly status: "queued"
  readonly queueId: string | null
}

export type AcpUpdateContent =
  | { readonly type: "text"; readonly text: string }
  | { readonly type: "image"; readonly mimeType: string; readonly data: string }

export type AcpToolStatus = "in_progress" | "completed" | "failed"

export type AcpContextEditPhase = "accepted" | "reverted"
export type AcpCompactionReason = "threshold" | "overflow" | "fallback"
export type AcpCompactionStatus = "completed" | "failed"

/** OpenAgent-namespaced ACP update: a model-managed transcript edit was accepted or reverted. */
export interface AcpContextEditedUpdate {
  readonly sessionUpdate: "openagent_context_edited"
  readonly phase: AcpContextEditPhase
  readonly when: string
  readonly itemsBefore?: number
  readonly itemsAfter?: number
  readonly tailItems?: number
  readonly bytesBefore?: number
  readonly bytesAfter?: number
  readonly tokensBefore?: number
  readonly tokensAfterEstimate?: number
  readonly imagesBefore?: number
  readonly imagesAfter?: number
  readonly viewedImages?: number
  readonly errorSummary?: string
}

export interface AcpCompactionStartUpdate {
  readonly sessionUpdate: "openagent_compaction_start"
  readonly tokensBefore: number
  readonly reason: AcpCompactionReason
}

export interface AcpCompactionFinishUpdate {
  readonly sessionUpdate: "openagent_compaction_finish"
  readonly status: AcpCompactionStatus
  readonly tokensBefore: number
  readonly reason: AcpCompactionReason
  readonly tokensAfterEstimate?: number
  readonly oldItems?: number
  readonly newItems?: number
  readonly errorSummary?: string
}

/** Cumulative session meter; absent fields are unknown and present zeroes are measured. */
export interface AcpUsageUpdate {
  readonly sessionUpdate: "openagent_usage"
  readonly costKnown: boolean
  readonly inputTokens?: number
  readonly cachedTokens?: number
  readonly cacheWriteTokens?: number
  readonly outputTokens?: number
  readonly reasoningTokens?: number
  readonly contextTokens?: number
  readonly contextWindow?: number
  readonly costUsd?: number
  readonly modelCalls?: number
  readonly modelLatencyMs?: number
  readonly contextEdits?: number
}

export type AcpSessionUpdatePayload =
  | {
      readonly sessionUpdate: "agent_message_chunk" | "agent_thought_chunk" | "user_message_chunk"
      readonly content: AcpUpdateContent
    }
  | {
      readonly sessionUpdate: "tool_call"
      readonly toolCallId: string
      readonly title: string
      readonly kind: string
      readonly status: AcpToolStatus
      readonly rawInput: Readonly<Record<string, unknown>>
    }
  | {
      readonly sessionUpdate: "tool_call_update"
      readonly toolCallId: string
      readonly status: AcpToolStatus
      readonly content: ReadonlyArray<{
        readonly type: "content"
        readonly content: { readonly type: "text"; readonly text: string }
      }>
    }
  | AcpContextEditedUpdate
  | AcpCompactionStartUpdate
  | AcpCompactionFinishUpdate
  | AcpUsageUpdate

export interface OrderedSessionUpdate {
  readonly sessionKey: string
  readonly epoch: number
  readonly ordinal: number
  readonly sessionUpdate: AcpSessionUpdatePayload["sessionUpdate"]
  readonly content: AcpUpdateContent | ReadonlyArray<{ readonly type: "content"; readonly content: { readonly type: "text"; readonly text: string } }> | null
  readonly toolCallId: string | null
  readonly snapshot: AcpSessionUpdatePayload
}

export type SessionPhase = "new" | "loading" | "idle" | "prompting" | "draining" | "closed"

export interface SessionStateRecord {
  readonly generation: string
  readonly sessionId: string
  readonly cwd: string
  readonly phase: SessionPhase
  readonly currentPromptId: number | null
  readonly replayEpoch: number
  readonly deliveryOrdinal: number
}

export type RequestCompletion = "allocated" | "pending" | "resolved" | "rejected" | "cancelled" | "timed_out"

export type AcpMethod =
  | "initialize"
  | "session/new"
  | "session/load"
  | "session/prompt"
  | "session/cancel"
  | "openagent/session/configure"
  | "openagent/session/steer"
  | "openagent/session/queue_edit"
  | "openagent/session/queue_withdraw"

export interface RequestRecord {
  readonly generation: string
  readonly id: number
  readonly method: AcpMethod
  readonly sessionId: string | null
  readonly deadline: number
  readonly completion: RequestCompletion
}

export interface ToolCallSnapshot {
  readonly toolCallId: string
  readonly status: AcpToolStatus
  readonly text: string
}

export interface FrameDecodeCounters {
  readonly invalidUtf8: number
  readonly malformedJson: number
  readonly invalidEnvelope: number
  readonly unknownReplies: number
  readonly duplicateReplies: number
}

export function transitionSessionPhase(current: SessionPhase, event: "load" | "ready" | "prompt" | "abort" | "reply" | "close"): SessionPhase {
  switch (event) {
    case "load":
      if (current === "idle" || current === "new") return "loading"
      break
    case "ready":
      if (current === "new" || current === "loading" || current === "draining") return "idle"
      break
    case "prompt":
      if (current === "idle") return "prompting"
      break
    case "abort":
      if (current === "prompting") return "draining"
      if (current === "draining") return "draining"
      break
    case "reply":
      if (current === "prompting" || current === "draining") return "idle"
      break
    case "close":
      return "closed"
  }
  throw new FreehandAcpError("STATE_CONFLICT", `Illegal ACP session transition: ${current} + ${event}`)
}

export function transitionRequestCompletion(
  current: RequestCompletion,
  event: "send" | "resolve" | "reject" | "cancel" | "timeout",
): RequestCompletion {
  switch (event) {
    case "send":
      if (current === "allocated") return "pending"
      break
    case "resolve":
      if (current === "pending") return "resolved"
      break
    case "reject":
      if (current === "pending") return "rejected"
      break
    case "cancel":
      if (current === "allocated" || current === "pending") return "cancelled"
      break
    case "timeout":
      if (current === "pending") return "timed_out"
      break
  }
  throw new FreehandAcpError("STATE_CONFLICT", `Illegal ACP request transition: ${current} + ${event}`)
}
