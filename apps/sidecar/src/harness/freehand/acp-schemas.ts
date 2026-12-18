import {
  FreehandAcpError,
  type AcpCompactionFinishUpdate,
  type AcpCompactionReason,
  type AcpCompactionStartUpdate,
  type AcpCompactionStatus,
  type AcpContextEditedUpdate,
  type AcpContextEditPhase,
  type AcpInitializeResult,
  type AcpPromptResult,
  type AcpSessionNewResult,
  type AcpSessionUpdatePayload,
  type AcpStopReason,
  type AcpToolStatus,
  type AcpUpdateContent,
  type AcpUsageUpdate,
} from "./acp-contracts.ts"

const SESSION_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_.-]*$/
const VALID_STOP_REASONS = new Set<AcpStopReason>([
  "end_turn",
  "refusal",
  "max_turn_requests",
  "max_tokens",
  "cancelled",
])
const VALID_TOOL_STATUS = new Set<AcpToolStatus>(["in_progress", "completed", "failed"])

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}

export function isValidSessionId(value: unknown): value is string {
  return typeof value === "string" && SESSION_ID_RE.test(value)
}

export type JsonRpcInboundMessage =
  | {
      readonly kind: "response"
      readonly id: number
      readonly result?: unknown
      readonly error?: { readonly code: number; readonly message: string }
    }
  | {
      readonly kind: "notification"
      readonly method: string
      readonly params: Record<string, unknown>
    }
  | {
      readonly kind: "unsolicited-error"
      readonly error: { readonly code: number; readonly message: string }
    }

export function parseJsonRpcEnvelope(raw: unknown): JsonRpcInboundMessage | null {
  if (!isRecord(raw) || raw.jsonrpc !== "2.0") {
    return null
  }
  const hasId = Object.prototype.hasOwnProperty.call(raw, "id")
  const hasMethod = typeof raw.method === "string"

  if (hasMethod && !hasId) {
    const params = raw.params === undefined ? {} : raw.params
    if (!isRecord(params)) {
      return null
    }
    return { kind: "notification", method: raw.method as string, params }
  }

  if (!hasMethod && hasId) {
    const hasResult = Object.prototype.hasOwnProperty.call(raw, "result")
    const hasError = Object.prototype.hasOwnProperty.call(raw, "error")
    if (hasResult === hasError) {
      return null
    }
    if (raw.id === null && hasError) {
      if (!isRecord(raw.error) || typeof raw.error.code !== "number" || !Number.isInteger(raw.error.code) || typeof raw.error.message !== "string") {
        return null
      }
      return {
        kind: "unsolicited-error",
        error: { code: raw.error.code, message: raw.error.message },
      }
    }
    if (typeof raw.id !== "number" || !Number.isSafeInteger(raw.id) || raw.id < 1) {
      return null
    }
    if (hasError) {
      if (!isRecord(raw.error) || typeof raw.error.code !== "number" || !Number.isInteger(raw.error.code) || typeof raw.error.message !== "string") {
        return null
      }
      return {
        kind: "response",
        id: raw.id,
        error: { code: raw.error.code, message: raw.error.message },
      }
    }
    return { kind: "response", id: raw.id, result: raw.result }
  }

  return null
}

export function parseInitializeResult(raw: unknown): AcpInitializeResult {
  if (!isRecord(raw)) {
    throw new FreehandAcpError("PROTOCOL_MISMATCH", "initialize result must be an object")
  }
  if (raw.protocolVersion !== 1) {
    throw new FreehandAcpError("PROTOCOL_MISMATCH", `Unsupported ACP protocolVersion: ${String(raw.protocolVersion)}`)
  }
  if (!isRecord(raw.agentInfo) || raw.agentInfo.name !== "freehand" || raw.agentInfo.version !== "0.1.5") {
    throw new FreehandAcpError("PROTOCOL_MISMATCH", "Unexpected ACP agentInfo identity")
  }
  if (!isRecord(raw.agentCapabilities) || raw.agentCapabilities.loadSession !== true) {
    throw new FreehandAcpError("PROTOCOL_MISMATCH", "ACP agentCapabilities.loadSession must be true")
  }
  return {
    protocolVersion: 1,
    agentInfo: { name: "freehand", version: "0.1.5" },
    loadSession: true,
  }
}

export function parseSessionNewResult(raw: unknown): AcpSessionNewResult {
  if (!isRecord(raw) || !isValidSessionId(raw.sessionId)) {
    throw new FreehandAcpError("PROTOCOL_MISMATCH", "session/new result requires valid sessionId")
  }
  return { sessionId: raw.sessionId }
}

export function parseSessionLoadResult(raw: unknown): Record<string, never> {
  if (!isRecord(raw)) {
    throw new FreehandAcpError("PROTOCOL_MISMATCH", "session/load result must be an object")
  }
  return {}
}

export function parseSessionPromptResult(raw: unknown): AcpPromptResult {
  if (!isRecord(raw) || typeof raw.stopReason !== "string" || !VALID_STOP_REASONS.has(raw.stopReason as AcpStopReason)) {
    throw new FreehandAcpError("PROTOCOL_MISMATCH", "session/prompt result requires valid stopReason")
  }
  return { stopReason: raw.stopReason as AcpStopReason }
}

const MAX_CONTEXT_LABEL_CHARS = 120
const MAX_CONTEXT_ERROR_CHARS = 240
const MAX_COST_USD = 1_000_000
const CONTEXT_EDIT_PHASES = new Set<AcpContextEditPhase>(["accepted", "reverted"])
const COMPACTION_REASONS = new Set<AcpCompactionReason>(["threshold", "overflow", "fallback"])
const COMPACTION_STATUSES = new Set<AcpCompactionStatus>(["completed", "failed"])

class InvalidOpenAgentUpdate extends Error {}

function presentValue(obj: Record<string, unknown>, key: string): unknown {
  if (!Object.prototype.hasOwnProperty.call(obj, key)) return undefined
  const value = obj[key]
  return value === null ? undefined : value
}

function optionalCount(obj: Record<string, unknown>, key: string): number | undefined {
  const value = presentValue(obj, key)
  if (value === undefined) return undefined
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) {
    throw new InvalidOpenAgentUpdate(`${key} must be a non-negative safe integer`)
  }
  return value
}

function optionalPositiveCount(obj: Record<string, unknown>, key: string): number | undefined {
  const value = optionalCount(obj, key)
  if (value !== undefined && value < 1) {
    throw new InvalidOpenAgentUpdate(`${key} must be a positive safe integer`)
  }
  return value
}

function requiredCount(obj: Record<string, unknown>, key: string): number {
  const value = optionalCount(obj, key)
  if (value === undefined) throw new InvalidOpenAgentUpdate(`${key} is required`)
  return value
}

function optionalCost(obj: Record<string, unknown>, key: string): number | undefined {
  const value = presentValue(obj, key)
  if (value === undefined) return undefined
  if (typeof value !== "number" || !Number.isFinite(value) || value < 0 || value > MAX_COST_USD) {
    throw new InvalidOpenAgentUpdate(`${key} must be a finite non-negative cost`)
  }
  return value
}

function optionalLabel(
  obj: Record<string, unknown>,
  key: string,
  maxChars: number,
): string | undefined {
  const value = presentValue(obj, key)
  if (value === undefined) return undefined
  if (typeof value !== "string" || value.length > maxChars) {
    throw new InvalidOpenAgentUpdate(`${key} must be a bounded string`)
  }
  return value
}

function requiredLabel(obj: Record<string, unknown>, key: string, maxChars: number): string {
  const value = optionalLabel(obj, key, maxChars)
  if (value === undefined) throw new InvalidOpenAgentUpdate(`${key} is required`)
  return value
}

function requiredEnum<T extends string>(
  obj: Record<string, unknown>,
  key: string,
  allowed: ReadonlySet<string>,
): T {
  const value = presentValue(obj, key)
  if (typeof value !== "string" || !allowed.has(value)) {
    throw new InvalidOpenAgentUpdate(`${key} is not a recognized value`)
  }
  return value as T
}

function parseContextEditedUpdate(u: Record<string, unknown>): AcpContextEditedUpdate {
  const phase = requiredEnum<AcpContextEditPhase>(u, "phase", CONTEXT_EDIT_PHASES)
  const when = requiredLabel(u, "when", MAX_CONTEXT_LABEL_CHARS)
  const itemsBefore = optionalCount(u, "itemsBefore")
  const itemsAfter = optionalCount(u, "itemsAfter")
  const tailItems = optionalCount(u, "tailItems")
  const bytesBefore = optionalCount(u, "bytesBefore")
  const bytesAfter = optionalCount(u, "bytesAfter")
  const tokensBefore = optionalCount(u, "tokensBefore")
  const tokensAfterEstimate = optionalCount(u, "tokensAfterEstimate")
  const imagesBefore = optionalCount(u, "imagesBefore")
  const imagesAfter = optionalCount(u, "imagesAfter")
  const viewedImages = optionalCount(u, "viewedImages")
  const errorSummary = optionalLabel(u, "errorSummary", MAX_CONTEXT_ERROR_CHARS)
  return {
    sessionUpdate: "openagent_context_edited",
    phase,
    when,
    ...(itemsBefore !== undefined ? { itemsBefore } : {}),
    ...(itemsAfter !== undefined ? { itemsAfter } : {}),
    ...(tailItems !== undefined ? { tailItems } : {}),
    ...(bytesBefore !== undefined ? { bytesBefore } : {}),
    ...(bytesAfter !== undefined ? { bytesAfter } : {}),
    ...(tokensBefore !== undefined ? { tokensBefore } : {}),
    ...(tokensAfterEstimate !== undefined ? { tokensAfterEstimate } : {}),
    ...(imagesBefore !== undefined ? { imagesBefore } : {}),
    ...(imagesAfter !== undefined ? { imagesAfter } : {}),
    ...(viewedImages !== undefined ? { viewedImages } : {}),
    ...(errorSummary !== undefined ? { errorSummary } : {}),
  }
}

function parseCompactionStartUpdate(u: Record<string, unknown>): AcpCompactionStartUpdate {
  return {
    sessionUpdate: "openagent_compaction_start",
    tokensBefore: requiredCount(u, "tokensBefore"),
    reason: requiredEnum<AcpCompactionReason>(u, "reason", COMPACTION_REASONS),
  }
}

function parseCompactionFinishUpdate(u: Record<string, unknown>): AcpCompactionFinishUpdate {
  const status = requiredEnum<AcpCompactionStatus>(u, "status", COMPACTION_STATUSES)
  const tokensBefore = requiredCount(u, "tokensBefore")
  const reason = requiredEnum<AcpCompactionReason>(u, "reason", COMPACTION_REASONS)
  const tokensAfterEstimate = optionalCount(u, "tokensAfterEstimate")
  const oldItems = optionalCount(u, "oldItems")
  const newItems = optionalCount(u, "newItems")
  const errorSummary = optionalLabel(u, "errorSummary", MAX_CONTEXT_ERROR_CHARS)
  return {
    sessionUpdate: "openagent_compaction_finish",
    status,
    tokensBefore,
    reason,
    ...(tokensAfterEstimate !== undefined ? { tokensAfterEstimate } : {}),
    ...(oldItems !== undefined ? { oldItems } : {}),
    ...(newItems !== undefined ? { newItems } : {}),
    ...(errorSummary !== undefined ? { errorSummary } : {}),
  }
}

function parseUsageUpdate(u: Record<string, unknown>): AcpUsageUpdate {
  const costKnown = presentValue(u, "costKnown")
  if (typeof costKnown !== "boolean") {
    throw new InvalidOpenAgentUpdate("costKnown must be a boolean")
  }
  const inputTokens = optionalCount(u, "inputTokens")
  const cachedTokens = optionalCount(u, "cachedTokens")
  const cacheWriteTokens = optionalCount(u, "cacheWriteTokens")
  const outputTokens = optionalCount(u, "outputTokens")
  const reasoningTokens = optionalCount(u, "reasoningTokens")
  const contextTokens = optionalCount(u, "contextTokens")
  const contextWindow = optionalPositiveCount(u, "contextWindow")
  const costUsd = optionalCost(u, "costUsd")
  const modelCalls = optionalCount(u, "modelCalls")
  const modelLatencyMs = optionalCount(u, "modelLatencyMs")
  const contextEdits = optionalCount(u, "contextEdits")
  return {
    sessionUpdate: "openagent_usage",
    costKnown,
    ...(inputTokens !== undefined ? { inputTokens } : {}),
    ...(cachedTokens !== undefined ? { cachedTokens } : {}),
    ...(cacheWriteTokens !== undefined ? { cacheWriteTokens } : {}),
    ...(outputTokens !== undefined ? { outputTokens } : {}),
    ...(reasoningTokens !== undefined ? { reasoningTokens } : {}),
    ...(contextTokens !== undefined ? { contextTokens } : {}),
    ...(contextWindow !== undefined ? { contextWindow } : {}),
    ...(costUsd !== undefined ? { costUsd } : {}),
    ...(modelCalls !== undefined ? { modelCalls } : {}),
    ...(modelLatencyMs !== undefined ? { modelLatencyMs } : {}),
    ...(contextEdits !== undefined ? { contextEdits } : {}),
  }
}

function parseOpenAgentUpdate(u: Record<string, unknown>, kind: unknown): AcpSessionUpdatePayload | null {
  try {
    if (kind === "openagent_context_edited") return parseContextEditedUpdate(u)
    if (kind === "openagent_compaction_start") return parseCompactionStartUpdate(u)
    if (kind === "openagent_compaction_finish") return parseCompactionFinishUpdate(u)
    if (kind === "openagent_usage") return parseUsageUpdate(u)
    return null
  } catch (error: unknown) {
    if (error instanceof InvalidOpenAgentUpdate) return null
    throw error
  }
}

function parseUpdateContent(raw: unknown, allowImage: boolean): AcpUpdateContent {
  if (!isRecord(raw) || typeof raw.type !== "string") {
    throw new FreehandAcpError("PROTOCOL_MISMATCH", "session/update content must have a type")
  }
  if (raw.type === "text" && typeof raw.text === "string") {
    return { type: "text", text: raw.text }
  }
  if (allowImage && raw.type === "image" && typeof raw.mimeType === "string" && typeof raw.data === "string") {
    return { type: "image", mimeType: raw.mimeType, data: raw.data }
  }
  throw new FreehandAcpError("PROTOCOL_MISMATCH", `Unsupported session/update content type: ${raw.type}`)
}

export function parseSessionUpdateNotification(
  params: Record<string, unknown>,
): { readonly sessionId: string; readonly update: AcpSessionUpdatePayload } | null {
  if (!isValidSessionId(params.sessionId) || !isRecord(params.update)) {
    return null
  }
  const u = params.update
  const kind = u.sessionUpdate
  try {
    if (kind === "agent_message_chunk" || kind === "agent_thought_chunk") {
      const content = parseUpdateContent(u.content, false)
      return { sessionId: params.sessionId, update: { sessionUpdate: kind, content } }
    }
    if (kind === "user_message_chunk") {
      const content = parseUpdateContent(u.content, true)
      return { sessionId: params.sessionId, update: { sessionUpdate: kind, content } }
    }
    if (kind === "tool_call") {
      if (
        typeof u.toolCallId !== "string" ||
        u.toolCallId.length === 0 ||
        typeof u.title !== "string" ||
        typeof u.kind !== "string" ||
        typeof u.status !== "string" ||
        !VALID_TOOL_STATUS.has(u.status as AcpToolStatus) ||
        !isRecord(u.rawInput)
      ) {
        return null
      }
      return {
        sessionId: params.sessionId,
        update: {
          sessionUpdate: "tool_call",
          toolCallId: u.toolCallId,
          title: u.title,
          kind: u.kind,
          status: u.status as AcpToolStatus,
          rawInput: { ...u.rawInput },
        },
      }
    }
    if (kind === "tool_call_update") {
      if (
        typeof u.toolCallId !== "string" ||
        u.toolCallId.length === 0 ||
        typeof u.status !== "string" ||
        !VALID_TOOL_STATUS.has(u.status as AcpToolStatus) ||
        !Array.isArray(u.content)
      ) {
        return null
      }
      const items: Array<{ readonly type: "content"; readonly content: { readonly type: "text"; readonly text: string } }> = []
      for (const item of u.content) {
        if (!isRecord(item) || item.type !== "content" || !isRecord(item.content) || item.content.type !== "text" || typeof item.content.text !== "string") {
          return null
        }
        items.push({ type: "content", content: { type: "text", text: item.content.text } })
      }
      return {
        sessionId: params.sessionId,
        update: {
          sessionUpdate: "tool_call_update",
          toolCallId: u.toolCallId,
          status: u.status as AcpToolStatus,
          content: items,
        },
      }
    }
    if (typeof kind === "string" && kind.startsWith("openagent_")) {
      const openAgentUpdate = parseOpenAgentUpdate(u, kind)
      return openAgentUpdate === null ? null : { sessionId: params.sessionId, update: openAgentUpdate }
    }
  } catch {
    return null
  }
  return null
}
