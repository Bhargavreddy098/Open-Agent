import { createHmac, randomBytes, timingSafeEqual } from "node:crypto"
import { spawn } from "node:child_process"
import type { Readable, Writable } from "node:stream"
import { Secret } from "@openagent/ai"
import { validateTrustedInferenceUrl } from "../../agent/model.ts"
import type { HarnessClock } from "./process-contracts.ts"

export const GRANT_TTL_MS = 15 * 60 * 1000
export const MAX_BRIDGE_HEADER_BYTES = 16 * 1024
export const MAX_BRIDGE_BODY_BYTES = 16 * 1024 * 1024
export const BRIDGE_REQUEST_RECEIPT_MS = 10_000
export const SSE_IDLE_TIMEOUT_MS = 30_000
export const MAX_SSE_EVENT_BYTES = 16 * 1024 * 1024
export const RELAY_PROTOCOL_VERSION = 1
export const MAX_RELAY_RECORD_BYTES = 96 * 1024
export const MAX_RELAY_CHUNK_BYTES = 64 * 1024
export const TURN_RETRY_MAX_FAILURES = 3
export const TURN_RETRY_WATCHDOG_MS = 10_000

const CANONICAL_BEARER_RE = /^[A-Za-z0-9_-]{43}$/
const GRANT_DOMAIN = "openagent:freehand:grant:v1"

const defaultClock: HarnessClock = {
  now: () => Date.now(),
  setTimeout: (cb, ms) => globalThis.setTimeout(cb, ms),
  clearTimeout: (handle) => globalThis.clearTimeout(handle),
}

export type BridgeErrorCode =
  | "INVALID_REQUEST"
  | "AUTH_INVALID"
  | "GRANT_REVOKED"
  | "BUDGET_EXCEEDED"
  | "PRICING_UNKNOWN"
  | "MODEL_LIMITS_INVALID"
  | "ROUTE_FORBIDDEN"
  | "METHOD_NOT_ALLOWED"
  | "PAYLOAD_TOO_LARGE"
  | "RATE_LIMITED"
  | "GATEWAY_ERROR"
  | "GATEWAY_TIMEOUT"
  | "UNCERTAIN_SPEND"
  | "RELAY_ERROR"

export class FreehandBridgeError extends Error {
  readonly status: number
  readonly code: BridgeErrorCode
  readonly retryAfter?: string

  constructor(
    status: number,
    code: BridgeErrorCode,
    message: string,
    options?: { readonly retryAfter?: string; readonly cause?: unknown },
  ) {
    super(message, options?.cause !== undefined ? { cause: options.cause } : undefined)
    this.name = "FreehandBridgeError"
    this.status = status
    this.code = code
    if (options?.retryAfter !== undefined) {
      this.retryAfter = options.retryAfter
    }
  }
}

export interface ModelPricingAndLimitsSnapshot {
  readonly pricingVersion: string
  readonly providerId: string
  readonly pinnedModel: string
  readonly contextWindow: number
  readonly maxOutputTokens: number
  readonly inputRate: number
  readonly outputRate: number
}

export interface RunCeilings {
  readonly requests: number
  readonly tokens: number
  readonly cost: number
}

export interface LedgerAmounts {
  readonly requests: number
  readonly tokens: number
  readonly cost: number
}

export type RunLedgerStatus = "open" | "exhausted" | "uncertain" | "closed"

export interface RunLedger {
  readonly runId: string
  snapshot: ModelPricingAndLimitsSnapshot
  readonly ceilings: RunCeilings
  spent: LedgerAmounts
  reserved: LedgerAmounts
  attemptSequence: number
  status: RunLedgerStatus
}

export interface ValidatedUsage {
  readonly promptTokens: number
  readonly completionTokens: number
  readonly cachedTokens: number
  readonly cacheWriteTokens: number
  readonly reasoningTokens: number
}

export type AttemptStatus = "reserved" | "dispatched" | "streaming" | "reconciled" | "released" | "uncertain"

export interface AttemptRecord {
  readonly runId: string
  readonly attemptNumber: number
  readonly reservation: LedgerAmounts
  readonly abortController: AbortController
  finalUsage: ValidatedUsage | null
  status: AttemptStatus
}

export type GrantStatus = "issued" | "active" | "revoked"

export interface GrantRecord {
  readonly generation: string
  nonce: Uint8Array
  readonly connectionId: string
  pinnedModel: string
  readonly hostSessionBinding: string
  expiresAt: number
  activeRunId: string | null
  status: GrantStatus
  bearerToken: string
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}

function assertPositiveSafeInt(value: unknown, code: BridgeErrorCode, label: string): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 1) {
    throw new FreehandBridgeError(403, code, `${label} must be a positive safe integer`)
  }
  return value
}

function assertNonNegativeSafeInt(value: unknown, code: BridgeErrorCode, label: string): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) {
    throw new FreehandBridgeError(403, code, `${label} must be a non-negative safe integer`)
  }
  return value
}

/**
 * Validates and deep-freezes a ModelPricingAndLimitsSnapshot before grant or dispatch.
 */
export function freezePricingAndLimitsSnapshot(
  raw: ModelPricingAndLimitsSnapshot,
  expected?: { readonly providerId?: string; readonly pinnedModel?: string },
): ModelPricingAndLimitsSnapshot {
  if (!isPlainObject(raw)) {
    throw new FreehandBridgeError(403, "PRICING_UNKNOWN", "Missing model pricing and limits snapshot")
  }
  if (typeof raw.pricingVersion !== "string" || raw.pricingVersion.trim().length === 0) {
    throw new FreehandBridgeError(403, "PRICING_UNKNOWN", "Missing pricingVersion")
  }
  if (typeof raw.providerId !== "string" || raw.providerId.trim().length === 0) {
    throw new FreehandBridgeError(403, "MODEL_LIMITS_INVALID", "Missing providerId")
  }
  if (typeof raw.pinnedModel !== "string" || raw.pinnedModel.trim().length === 0) {
    throw new FreehandBridgeError(403, "MODEL_LIMITS_INVALID", "Missing pinnedModel")
  }
  if (expected?.providerId !== undefined && raw.providerId !== expected.providerId) {
    throw new FreehandBridgeError(403, "MODEL_LIMITS_INVALID", "Snapshot providerId mismatch")
  }
  if (expected?.pinnedModel !== undefined && raw.pinnedModel !== expected.pinnedModel) {
    throw new FreehandBridgeError(403, "MODEL_LIMITS_INVALID", "Snapshot pinnedModel mismatch")
  }

  const contextWindow = assertPositiveSafeInt(raw.contextWindow, "MODEL_LIMITS_INVALID", "contextWindow")
  const maxOutputTokens = assertPositiveSafeInt(raw.maxOutputTokens, "MODEL_LIMITS_INVALID", "maxOutputTokens")
  if (maxOutputTokens > contextWindow) {
    throw new FreehandBridgeError(403, "MODEL_LIMITS_INVALID", "maxOutputTokens exceeds contextWindow")
  }

  const inputRate = assertNonNegativeSafeInt(raw.inputRate, "PRICING_UNKNOWN", "inputRate")
  const outputRate = assertNonNegativeSafeInt(raw.outputRate, "PRICING_UNKNOWN", "outputRate")

  return Object.freeze({
    pricingVersion: raw.pricingVersion.trim(),
    providerId: raw.providerId.trim(),
    pinnedModel: raw.pinnedModel.trim(),
    contextWindow,
    maxOutputTokens,
    inputRate,
    outputRate,
  })
}

/**
 * Exact integer ceiling arithmetic for micro-USD per million tokens.
 */
export function computeMicroUsdCost(tokens: number, rateMicroUsdPerMillion: number): number {
  const safeTokens = assertNonNegativeSafeInt(tokens, "INVALID_REQUEST", "tokens")
  const safeRate = assertNonNegativeSafeInt(rateMicroUsdPerMillion, "PRICING_UNKNOWN", "rate")
  if (safeTokens === 0 || safeRate === 0) return 0
  const product = BigInt(safeTokens) * BigInt(safeRate)
  const ceilMicro = (product + 999_999n) / 1_000_000n
  if (ceilMicro > BigInt(Number.MAX_SAFE_INTEGER)) {
    throw new FreehandBridgeError(403, "BUDGET_EXCEEDED", "Computed micro-USD cost exceeds safe integer range")
  }
  return Number(ceilMicro)
}

export function createRunLedger(
  runId: string,
  snapshot: ModelPricingAndLimitsSnapshot,
  ceilings: RunCeilings,
): RunLedger {
  if (typeof runId !== "string" || runId.trim().length === 0) {
    throw new FreehandBridgeError(400, "INVALID_REQUEST", "runId is required")
  }
  const frozenSnapshot = freezePricingAndLimitsSnapshot(snapshot)
  const frozenCeilings = Object.freeze({
    requests: assertPositiveSafeInt(ceilings.requests, "MODEL_LIMITS_INVALID", "ceilings.requests"),
    tokens: assertPositiveSafeInt(ceilings.tokens, "MODEL_LIMITS_INVALID", "ceilings.tokens"),
    cost: assertPositiveSafeInt(ceilings.cost, "MODEL_LIMITS_INVALID", "ceilings.cost"),
  })
  return {
    runId,
    snapshot: frozenSnapshot,
    ceilings: frozenCeilings,
    spent: { requests: 0, tokens: 0, cost: 0 },
    reserved: { requests: 0, tokens: 0, cost: 0 },
    attemptSequence: 0,
    status: "open",
  }
}

export function reserveRunAttempt(
  ledger: RunLedger,
  tighterInputBound?: number,
): AttemptRecord {
  if (ledger.status !== "open") {
    const code: BridgeErrorCode = ledger.status === "uncertain" ? "UNCERTAIN_SPEND" : "BUDGET_EXCEEDED"
    throw new FreehandBridgeError(403, code, `Run ledger is ${ledger.status}`)
  }

  const inputBound =
    tighterInputBound !== undefined
      ? Math.min(ledger.snapshot.contextWindow, assertNonNegativeSafeInt(tighterInputBound, "INVALID_REQUEST", "inputBound"))
      : ledger.snapshot.contextWindow
  const outputBound = ledger.snapshot.maxOutputTokens
  const candidateTokens = inputBound + outputBound
  const candidateCost =
    computeMicroUsdCost(inputBound, ledger.snapshot.inputRate) +
    computeMicroUsdCost(outputBound, ledger.snapshot.outputRate)

  const nextReq = ledger.spent.requests + ledger.reserved.requests + 1
  const nextTokens = ledger.spent.tokens + ledger.reserved.tokens + candidateTokens
  const nextCost = ledger.spent.cost + ledger.reserved.cost + candidateCost

  if (
    nextReq > ledger.ceilings.requests ||
    nextTokens > ledger.ceilings.tokens ||
    nextCost > ledger.ceilings.cost
  ) {
    throw new FreehandBridgeError(403, "BUDGET_EXCEEDED", "Run budget ceiling reached")
  }

  ledger.attemptSequence += 1
  ledger.reserved = {
    requests: ledger.reserved.requests + 1,
    tokens: ledger.reserved.tokens + candidateTokens,
    cost: ledger.reserved.cost + candidateCost,
  }

  return {
    runId: ledger.runId,
    attemptNumber: ledger.attemptSequence,
    reservation: { requests: 1, tokens: candidateTokens, cost: candidateCost },
    abortController: new AbortController(),
    finalUsage: null,
    status: "reserved",
  }
}

export function markAttemptDispatched(ledger: RunLedger, attempt: AttemptRecord): void {
  if (attempt.status !== "reserved") {
    throw new FreehandBridgeError(500, "UNCERTAIN_SPEND", "Attempt already dispatched or settled")
  }
  ledger.reserved = {
    ...ledger.reserved,
    requests: Math.max(0, ledger.reserved.requests - attempt.reservation.requests),
  }
  ledger.spent = {
    ...ledger.spent,
    requests: ledger.spent.requests + attempt.reservation.requests,
  }
  attempt.status = "dispatched"
}

export function releasePreDispatchAttempt(ledger: RunLedger, attempt: AttemptRecord): void {
  if (attempt.status !== "reserved") return
  ledger.reserved = {
    requests: Math.max(0, ledger.reserved.requests - attempt.reservation.requests),
    tokens: Math.max(0, ledger.reserved.tokens - attempt.reservation.tokens),
    cost: Math.max(0, ledger.reserved.cost - attempt.reservation.cost),
  }
  attempt.status = "released"
}

export function markAttemptUncertain(ledger: RunLedger, attempt: AttemptRecord): void {
  if (attempt.status === "reconciled" || attempt.status === "released" || attempt.status === "uncertain") {
    return
  }
  attempt.status = "uncertain"
  ledger.status = "uncertain"
}

export function validateChatUsage(raw: unknown): ValidatedUsage | null {
  if (!isPlainObject(raw)) return null
  const promptTokens = raw.prompt_tokens
  const completionTokens = raw.completion_tokens
  if (
    typeof promptTokens !== "number" ||
    !Number.isSafeInteger(promptTokens) ||
    promptTokens < 0 ||
    typeof completionTokens !== "number" ||
    !Number.isSafeInteger(completionTokens) ||
    completionTokens < 0
  ) {
    return null
  }
  const pDetails = isPlainObject(raw.prompt_tokens_details) ? raw.prompt_tokens_details : {}
  const cDetails = isPlainObject(raw.completion_tokens_details) ? raw.completion_tokens_details : {}
  const cachedTokens = pDetails.cached_tokens ?? 0
  const cacheWriteTokens = pDetails.cache_write_tokens ?? 0
  const reasoningTokens = cDetails.reasoning_tokens ?? 0
  if (
    typeof cachedTokens !== "number" ||
    !Number.isSafeInteger(cachedTokens) ||
    cachedTokens < 0 ||
    typeof cacheWriteTokens !== "number" ||
    !Number.isSafeInteger(cacheWriteTokens) ||
    cacheWriteTokens < 0 ||
    typeof reasoningTokens !== "number" ||
    !Number.isSafeInteger(reasoningTokens) ||
    reasoningTokens < 0
  ) {
    return null
  }
  if (cachedTokens + cacheWriteTokens > promptTokens || reasoningTokens > completionTokens) {
    return null
  }
  return {
    promptTokens,
    completionTokens,
    cachedTokens,
    cacheWriteTokens,
    reasoningTokens,
  }
}

export function reconcileAttemptUsage(ledger: RunLedger, attempt: AttemptRecord, usage: ValidatedUsage): void {
  if (attempt.status !== "dispatched" && attempt.status !== "streaming") {
    throw new FreehandBridgeError(500, "UNCERTAIN_SPEND", "Duplicate or invalid attempt reconciliation")
  }
  const actualTokens = usage.promptTokens + usage.completionTokens
  const actualCost =
    computeMicroUsdCost(usage.promptTokens, ledger.snapshot.inputRate) +
    computeMicroUsdCost(usage.completionTokens, ledger.snapshot.outputRate)

  if (actualTokens > attempt.reservation.tokens || actualCost > attempt.reservation.cost) {
    markAttemptUncertain(ledger, attempt)
    throw new FreehandBridgeError(500, "UNCERTAIN_SPEND", "Reported usage exceeded attempt reservation")
  }

  ledger.reserved = {
    ...ledger.reserved,
    tokens: Math.max(0, ledger.reserved.tokens - attempt.reservation.tokens),
    cost: Math.max(0, ledger.reserved.cost - attempt.reservation.cost),
  }
  ledger.spent = {
    ...ledger.spent,
    tokens: ledger.spent.tokens + actualTokens,
    cost: ledger.spent.cost + actualCost,
  }
  attempt.finalUsage = usage
  attempt.status = "reconciled"

  if (
    ledger.spent.requests >= ledger.ceilings.requests ||
    ledger.spent.tokens >= ledger.ceilings.tokens ||
    ledger.spent.cost >= ledger.ceilings.cost
  ) {
    if (ledger.status === "open") {
      ledger.status = "exhausted"
    }
  }
}

function lengthDelimitedPart(buf: Buffer | string): Buffer {
  const bytes = typeof buf === "string" ? Buffer.from(buf, "utf8") : buf
  const len = Buffer.allocUnsafe(4)
  len.writeUInt32BE(bytes.byteLength, 0)
  return Buffer.concat([len, bytes])
}

export function computeGrantBearer(
  hostSessionSecret: string,
  params: {
    readonly generation: string
    readonly nonce: Uint8Array
    readonly connectionId: string
    readonly pinnedModel: string
    readonly expiresAt: number
  },
): string {
  const input = Buffer.concat([
    lengthDelimitedPart(GRANT_DOMAIN),
    lengthDelimitedPart(params.generation),
    lengthDelimitedPart(Buffer.from(params.nonce)),
    lengthDelimitedPart(params.connectionId),
    lengthDelimitedPart(params.pinnedModel),
    lengthDelimitedPart(String(params.expiresAt)),
  ])
  return createHmac("sha256", Buffer.from(hostSessionSecret, "utf8")).update(input).digest("base64url")
}

export function computeHostSessionBinding(hostSessionSecret: string): string {
  return createHmac("sha256", Buffer.from(hostSessionSecret, "utf8")).update("openagent:session-binding:v1").digest("hex")
}

export function timingSafeEqualStrings(a: string, b: string): boolean {
  const bufA = Buffer.from(a, "utf8")
  const bufB = Buffer.from(b, "utf8")
  if (bufA.byteLength === 0 || bufA.byteLength !== bufB.byteLength) {
    return false
  }
  return timingSafeEqual(bufA, bufB)
}

export function issueWorkerGrant(
  hostSessionSecret: string,
  params: {
    readonly generation: string
    readonly connectionId: string
    readonly pinnedModel: string
    readonly clock?: HarnessClock
    readonly nonce?: Uint8Array
    readonly activeRunId?: string | null
  },
): GrantRecord {
  if (!hostSessionSecret || hostSessionSecret.trim().length === 0) {
    throw new FreehandBridgeError(401, "AUTH_INVALID", "Missing host session secret")
  }
  const clock = params.clock ?? defaultClock
  const nonce = params.nonce ?? new Uint8Array(randomBytes(32))
  if (nonce.byteLength !== 32) {
    throw new FreehandBridgeError(400, "INVALID_REQUEST", "Grant nonce must be 32 bytes")
  }
  const expiresAt = clock.now() + GRANT_TTL_MS
  const bearerToken = computeGrantBearer(hostSessionSecret, {
    generation: params.generation,
    nonce,
    connectionId: params.connectionId,
    pinnedModel: params.pinnedModel,
    expiresAt,
  })
  return {
    generation: params.generation,
    nonce,
    connectionId: params.connectionId,
    pinnedModel: params.pinnedModel,
    hostSessionBinding: computeHostSessionBinding(hostSessionSecret),
    expiresAt,
    activeRunId: params.activeRunId ?? null,
    status: "issued",
    bearerToken,
  }
}

export function verifyCanonicalGrantBearer(
  authorizationHeader: string | null,
  expectedToken: string,
): boolean {
  if (authorizationHeader === null || authorizationHeader.includes(",")) {
    return false
  }
  if (!authorizationHeader.startsWith("Bearer ")) {
    return false
  }
  const rawToken = authorizationHeader.slice("Bearer ".length)
  if (!CANONICAL_BEARER_RE.test(rawToken)) {
    return false
  }
  const providedBytes = Buffer.from(rawToken, "base64url")
  const expectedBytes = Buffer.from(expectedToken, "base64url")
  if (providedBytes.byteLength !== 32 || expectedBytes.byteLength !== 32) {
    return false
  }
  return timingSafeEqual(providedBytes, expectedBytes)
}

const FORBIDDEN_BODY_KEYS = new Set([
  "provider",
  "endpoint",
  "baseURL",
  "baseUrl",
  "api_base",
  "accounts",
  "request_extra",
  "fallback",
  "fallbacks",
  "models",
  "headers",
  "cookies",
  "x-bf-vk",
])

const ALLOWED_BODY_KEYS = new Set([
  "model",
  "messages",
  "stream",
  "stream_options",
  "tools",
  "tool_choice",
  "parallel_tool_calls",
  "max_tokens",
  "max_completion_tokens",
  "reasoning_effort",
  "temperature",
])

export function validateChatCompletionsBody(
  rawText: string,
  pinnedModel: string,
  maxOutputTokens: number,
): Record<string, unknown> {
  let parsed: unknown
  try {
    parsed = JSON.parse(rawText)
  } catch {
    throw new FreehandBridgeError(400, "INVALID_REQUEST", "Request body must be valid JSON")
  }
  if (!isPlainObject(parsed)) {
    throw new FreehandBridgeError(400, "INVALID_REQUEST", "Request body must be a JSON object")
  }

  for (const key of Object.keys(parsed)) {
    if (FORBIDDEN_BODY_KEYS.has(key) || !ALLOWED_BODY_KEYS.has(key)) {
      throw new FreehandBridgeError(403, "ROUTE_FORBIDDEN", `Forbidden or unsupported request field: ${key}`)
    }
  }

  if (parsed.model !== pinnedModel) {
    throw new FreehandBridgeError(403, "ROUTE_FORBIDDEN", "Model mismatch against pinned grant model")
  }
  if (parsed.stream !== true) {
    throw new FreehandBridgeError(400, "INVALID_REQUEST", "stream must be true")
  }
  if (!Array.isArray(parsed.messages) || parsed.messages.length === 0) {
    throw new FreehandBridgeError(400, "INVALID_REQUEST", "messages must be a non-empty array")
  }
  for (const msg of parsed.messages) {
    if (!isPlainObject(msg) || typeof msg.role !== "string") {
      throw new FreehandBridgeError(400, "INVALID_REQUEST", "Each message must be an object with role")
    }
  }

  const hasMaxTokens = parsed.max_tokens !== undefined
  const hasMaxCompletion = parsed.max_completion_tokens !== undefined
  if (hasMaxTokens && hasMaxCompletion) {
    throw new FreehandBridgeError(400, "INVALID_REQUEST", "Specify at most one output limit field")
  }

  const sanitized: Record<string, unknown> = {
    messages: parsed.messages,
    stream: true,
    stream_options: { include_usage: true },
  }
  if (parsed.tools !== undefined) {
    if (!Array.isArray(parsed.tools)) {
      throw new FreehandBridgeError(400, "INVALID_REQUEST", "tools must be an array")
    }
    sanitized.tools = parsed.tools
  }
  if (parsed.tool_choice !== undefined) sanitized.tool_choice = parsed.tool_choice
  if (parsed.parallel_tool_calls !== undefined) sanitized.parallel_tool_calls = parsed.parallel_tool_calls
  if (parsed.reasoning_effort !== undefined) sanitized.reasoning_effort = parsed.reasoning_effort
  if (parsed.temperature !== undefined) sanitized.temperature = parsed.temperature

  if (hasMaxTokens || hasMaxCompletion) {
    const key = hasMaxCompletion ? "max_completion_tokens" : "max_tokens"
    const rawLimit = parsed[key]
    if (typeof rawLimit !== "number" || !Number.isSafeInteger(rawLimit) || rawLimit < 1 || rawLimit > maxOutputTokens) {
      throw new FreehandBridgeError(400, "INVALID_REQUEST", `${key} must be between 1 and ${maxOutputTokens}`)
    }
    sanitized[key] = rawLimit
  } else {
    sanitized.max_completion_tokens = maxOutputTokens
  }

  return sanitized
}

export interface BridgeServerOptions {
  readonly hostSessionSecret: string
  readonly trustedBifrostBaseUrl: string
  readonly resolveCredential: (connectionId: string, model: string) => Promise<{ readonly providerId: string; readonly apiKey: Secret }>
  readonly snapshot: ModelPricingAndLimitsSnapshot
  readonly ceilings: RunCeilings
  readonly connectionId: string
  readonly pinnedModel: string
  readonly generation: string
  readonly runId: string
  readonly clock?: HarnessClock
  readonly fetchImpl?: typeof globalThis.fetch
  readonly realWorkerTextOnly?: boolean
  readonly onTerminalTurnAbort?: (reasonCode: BridgeErrorCode) => void
  readonly onGatewayDispatch?: () => void
}

export interface InferenceBridgeHandle {
  readonly url: string
  readonly port: number
  readonly grant: GrantRecord
  readonly ledger: RunLedger
  activateRun(runId: string): void
  /** Host-only mid-run model re-authorization; rotates the grant bearer and updates the pricing snapshot in place. */
  repinModel(params: {
    readonly pinnedModel: string
    readonly snapshot: ModelPricingAndLimitsSnapshot
  }): string
  revoke(reasonCode?: BridgeErrorCode): void
  abortActiveTurn(reasonCode?: BridgeErrorCode): void
  bindActiveAttemptAbort(abortFn: () => void): () => void
  getActiveRequestAbortCount(): number
  close(): Promise<void>
}

function sanitizeUpstreamError(status: number, retryAfterHeader: string | null): FreehandBridgeError {
  if (status === 401) {
    return new FreehandBridgeError(401, "AUTH_INVALID", "Upstream credential rejected")
  }
  if (status === 403) {
    return new FreehandBridgeError(403, "ROUTE_FORBIDDEN", "Upstream connection denied request")
  }
  if (status === 429) {
    return new FreehandBridgeError(429, "RATE_LIMITED", "Upstream rate limited", {
      ...(retryAfterHeader !== null ? { retryAfter: retryAfterHeader } : {}),
    })
  }
  if (status === 504) {
    return new FreehandBridgeError(504, "GATEWAY_TIMEOUT", "Upstream gateway timed out", {
      ...(retryAfterHeader !== null ? { retryAfter: retryAfterHeader } : {}),
    })
  }
  if (status >= 500) {
    return new FreehandBridgeError(502, "GATEWAY_ERROR", `Upstream gateway returned HTTP ${status}`, {
      ...(retryAfterHeader !== null ? { retryAfter: retryAfterHeader } : {}),
    })
  }
  return new FreehandBridgeError(502, "GATEWAY_ERROR", `Upstream error HTTP ${status}`)
}

function jsonBridgeErrorResponse(status: number, code: BridgeErrorCode, message: string, retryAfter?: string): Response {
  const headers: Record<string, string> = { "Content-Type": "application/json; charset=utf-8" }
  if (retryAfter !== undefined && status !== 401 && status !== 403) {
    headers["Retry-After"] = retryAfter
  }
  return new Response(JSON.stringify({ error: { code, message } }), { status, headers })
}

export function createInferenceBridge(options: BridgeServerOptions): InferenceBridgeHandle {
  const clock = options.clock ?? defaultClock
  const fetchImpl = options.fetchImpl ?? globalThis.fetch
  const trustedBaseUrl = validateTrustedInferenceUrl(options.trustedBifrostBaseUrl)

  // Validate snapshot & pricing strictly BEFORE creating grant
  const snapshot = freezePricingAndLimitsSnapshot(options.snapshot, {
    pinnedModel: options.pinnedModel,
  })
  const ledger = createRunLedger(options.runId, snapshot, options.ceilings)
  const grant = issueWorkerGrant(options.hostSessionSecret, {
    generation: options.generation,
    connectionId: options.connectionId,
    pinnedModel: options.pinnedModel,
    clock,
    activeRunId: null,
  })

  let closed = false
  let admissionClosed = false
  let retryFailureCount = 0
  let firstRetryFailureAtMs: number | null = null
  let retryWatchdogTimer: ReturnType<typeof globalThis.setTimeout> | null = null
  const activeAttempts = new Set<AttemptRecord>()
  const boundAbortCallbacks = new Set<() => void>()
  let abortedRequestsCount = 0

  const clearWatchdog = (): void => {
    if (retryWatchdogTimer !== null) {
      clock.clearTimeout(retryWatchdogTimer)
      retryWatchdogTimer = null
    }
  }

  const abortAllActiveAttempts = (reasonCode?: BridgeErrorCode): void => {
    admissionClosed = true
    clearWatchdog()
    for (const attempt of activeAttempts) {
      if (!attempt.abortController.signal.aborted) {
        abortedRequestsCount += 1
        attempt.abortController.abort(reasonCode)
      }
    }
    for (const cb of [...boundAbortCallbacks]) {
      try {
        cb()
      } catch (error: unknown) {
        void error
      }
    }
  }

  const recordRetryableFailure = (): boolean => {
    const now = clock.now()
    if (firstRetryFailureAtMs === null) {
      firstRetryFailureAtMs = now
      retryWatchdogTimer = clock.setTimeout(() => {
        if (!admissionClosed) {
          abortAllActiveAttempts("GATEWAY_TIMEOUT")
          options.onTerminalTurnAbort?.("GATEWAY_TIMEOUT")
        }
      }, TURN_RETRY_WATCHDOG_MS)
    }
    retryFailureCount += 1
    if (retryFailureCount >= TURN_RETRY_MAX_FAILURES || now - firstRetryFailureAtMs >= TURN_RETRY_WATCHDOG_MS) {
      abortAllActiveAttempts("GATEWAY_ERROR")
      options.onTerminalTurnAbort?.("GATEWAY_ERROR")
      return true
    }
    return false
  }

  const resetRetryTracking = (): void => {
    retryFailureCount = 0
    firstRetryFailureAtMs = null
    clearWatchdog()
  }

  const getGrantStatus = (): GrantStatus => grant.status

  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(request) {
      const url = new URL(request.url)

      // 1. Validate route, method, query, headers before auth or body
      if (url.pathname !== "/chat/completions") {
        return jsonBridgeErrorResponse(404, "ROUTE_FORBIDDEN", "Unknown bridge route")
      }
      if (request.method !== "POST") {
        return jsonBridgeErrorResponse(405, "METHOD_NOT_ALLOWED", "Only POST /chat/completions is allowed")
      }
      if (url.search !== "") {
        return jsonBridgeErrorResponse(403, "ROUTE_FORBIDDEN", "Query parameters are forbidden")
      }

      const hostHeader = request.headers.get("host")
      const expectedHostA = `127.0.0.1:${server.port}`
      const expectedHostB = `localhost:${server.port}`
      if (hostHeader !== null && hostHeader !== expectedHostA && hostHeader !== expectedHostB) {
        return jsonBridgeErrorResponse(403, "ROUTE_FORBIDDEN", "Unexpected Host header")
      }

      let headerSize = 0
      let headerOverflow = false
      request.headers.forEach((v, k) => {
        headerSize += k.length + v.length + 4
        if (headerSize > MAX_BRIDGE_HEADER_BYTES) {
          headerOverflow = true
        }
      })
      if (headerOverflow) {
        return jsonBridgeErrorResponse(413, "PAYLOAD_TOO_LARGE", "Headers exceed 16 KiB")
      }

      if (request.headers.get("content-encoding") !== null) {
        return jsonBridgeErrorResponse(400, "INVALID_REQUEST", "Compressed requests are forbidden")
      }
      if (request.headers.get("transfer-encoding")?.toLowerCase().includes("chunked") && request.headers.get("content-length") !== null) {
        return jsonBridgeErrorResponse(400, "INVALID_REQUEST", "Ambiguous HTTP framing rejected")
      }

      // 2. Authenticate BOTH X-OpenAgent-Session AND Grant Bearer independently before body/lookup
      const sessionHeader = request.headers.get("x-openagent-session")
      if (sessionHeader === null || sessionHeader.includes(",") || !timingSafeEqualStrings(sessionHeader, options.hostSessionSecret)) {
        return jsonBridgeErrorResponse(401, "AUTH_INVALID", "Missing or invalid host session header")
      }
      if (!verifyCanonicalGrantBearer(request.headers.get("authorization"), grant.bearerToken)) {
        return jsonBridgeErrorResponse(401, "AUTH_INVALID", "Missing or invalid worker grant")
      }
      if (grant.status === "revoked") {
        return jsonBridgeErrorResponse(403, "GRANT_REVOKED", "Worker grant has been revoked")
      }
      if (grant.status !== "active" || grant.activeRunId === null) {
        return jsonBridgeErrorResponse(403, "GRANT_REVOKED", "Worker grant is not active for a run")
      }
      if (clock.now() >= grant.expiresAt) {
        grant.status = "revoked"
        return jsonBridgeErrorResponse(403, "GRANT_REVOKED", "Worker grant has expired")
      }
      if (admissionClosed || closed) {
        return jsonBridgeErrorResponse(403, "BUDGET_EXCEEDED", "Bridge admission gate is closed")
      }

      // 3. Read bounded body (<= 16 MiB, <= 10 s receipt)
      let rawBody: string
      try {
        const contentLen = request.headers.get("content-length")
        if (contentLen !== null) {
          const parsedLen = Number.parseInt(contentLen, 10)
          if (!Number.isSafeInteger(parsedLen) || parsedLen < 0 || parsedLen > MAX_BRIDGE_BODY_BYTES) {
            return jsonBridgeErrorResponse(413, "PAYLOAD_TOO_LARGE", "Request body exceeds 16 MiB")
          }
        }
        rawBody = await new Promise<string>((resolveBody, rejectBody) => {
          const receiptTimer = clock.setTimeout(() => {
            rejectBody(new FreehandBridgeError(504, "GATEWAY_TIMEOUT", "Request body receipt timed out"))
          }, BRIDGE_REQUEST_RECEIPT_MS)
          void (async () => {
            try {
              const buf = Buffer.from(await request.arrayBuffer())
              clock.clearTimeout(receiptTimer)
              if (buf.byteLength > MAX_BRIDGE_BODY_BYTES) {
                rejectBody(new FreehandBridgeError(413, "PAYLOAD_TOO_LARGE", "Request body exceeds 16 MiB"))
                return
              }
              resolveBody(buf.toString("utf8"))
            } catch (err: unknown) {
              clock.clearTimeout(receiptTimer)
              rejectBody(err)
            }
          })()
        })
      } catch (error: unknown) {
        if (error instanceof FreehandBridgeError) {
          return jsonBridgeErrorResponse(error.status, error.code, error.message)
        }
        return jsonBridgeErrorResponse(400, "INVALID_REQUEST", "Failed reading request body")
      }

      // 4. Validate Chat Completions body once
      let sanitizedBody: Record<string, unknown>
      try {
        sanitizedBody = validateChatCompletionsBody(rawBody, grant.pinnedModel, ledger.snapshot.maxOutputTokens)
      } catch (error: unknown) {
        if (error instanceof FreehandBridgeError) {
          return jsonBridgeErrorResponse(error.status, error.code, error.message)
        }
        return jsonBridgeErrorResponse(400, "INVALID_REQUEST", "Invalid request body")
      }

      // 5. Synchronous atomic ledger reservation BEFORE credential lookup
      let attempt: AttemptRecord
      try {
        attempt = reserveRunAttempt(ledger)
      } catch (error: unknown) {
        if (error instanceof FreehandBridgeError) {
          if (error.code === "BUDGET_EXCEEDED" && activeAttempts.size === 0) {
            admissionClosed = true
            options.onTerminalTurnAbort?.("BUDGET_EXCEEDED")
          }
          return jsonBridgeErrorResponse(error.status, error.code, error.message)
        }
        return jsonBridgeErrorResponse(403, "BUDGET_EXCEEDED", "Budget admission rejected")
      }

      activeAttempts.add(attempt)
      const onClientAbort = (): void => {
        if (!attempt.abortController.signal.aborted) {
          abortedRequestsCount += 1
          attempt.abortController.abort("CLIENT_DISCONNECTED")
        }
      }
      request.signal.addEventListener("abort", onClientAbort, { once: true })

      // 6. Lazy credential lookup, recheck grant & provider identity after await
      let providerId: string
      let apiKey: Secret
      try {
        const resolved = await options.resolveCredential(grant.connectionId, grant.pinnedModel)
        providerId = resolved.providerId
        apiKey = resolved.apiKey
      } catch {
        releasePreDispatchAttempt(ledger, attempt)
        activeAttempts.delete(attempt)
        request.signal.removeEventListener("abort", onClientAbort)
        return jsonBridgeErrorResponse(403, "ROUTE_FORBIDDEN", "Connection or model unavailable")
      }

      if (
        closed ||
        admissionClosed ||
        getGrantStatus() !== "active" ||
        clock.now() >= grant.expiresAt ||
        attempt.abortController.signal.aborted
      ) {
        releasePreDispatchAttempt(ledger, attempt)
        activeAttempts.delete(attempt)
        request.signal.removeEventListener("abort", onClientAbort)
        const code: BridgeErrorCode = getGrantStatus() === "revoked" ? "GRANT_REVOKED" : "BUDGET_EXCEEDED"
        return jsonBridgeErrorResponse(403, code, "Grant revoked or turn aborted before dispatch")
      }

      if (providerId !== ledger.snapshot.providerId) {
        releasePreDispatchAttempt(ledger, attempt)
        activeAttempts.delete(attempt)
        request.signal.removeEventListener("abort", onClientAbort)
        return jsonBridgeErrorResponse(403, "ROUTE_FORBIDDEN", "Connection provider identity changed")
      }

      // 7. Dispatch to Bifrost (overwrite body.model, fresh x-bf-vk, redirect: "error")
      markAttemptDispatched(ledger, attempt)
      options.onGatewayDispatch?.()
      const upstreamPayload = JSON.stringify({
        ...sanitizedBody,
        model: `${providerId}/${grant.pinnedModel}`,
      })

      let upstreamResp: Response
      try {
        upstreamResp = await fetchImpl(`${trustedBaseUrl}/chat/completions`, {
          method: "POST",
          redirect: "error",
          signal: attempt.abortController.signal,
          headers: {
            "Content-Type": "application/json",
            Accept: "text/event-stream",
            "x-bf-vk": Secret.value(apiKey),
          },
          body: upstreamPayload,
        })
      } catch (error: unknown) {
        activeAttempts.delete(attempt)
        request.signal.removeEventListener("abort", onClientAbort)
        markAttemptUncertain(ledger, attempt)
        if (!attempt.abortController.signal.aborted) {
          recordRetryableFailure()
        }
        const isAbort = attempt.abortController.signal.aborted || (error instanceof Error && error.name === "AbortError")
        return jsonBridgeErrorResponse(
          isAbort ? 499 : 502,
          isAbort ? "GRANT_REVOKED" : "GATEWAY_ERROR",
          isAbort ? "Request cancelled" : "Upstream gateway connection failed",
        )
      }

      if (!upstreamResp.ok) {
        activeAttempts.delete(attempt)
        request.signal.removeEventListener("abort", onClientAbort)
        releaseNonStreamedCostReservation(ledger, attempt)
        const retryAfter = upstreamResp.headers.get("retry-after")
        const err = sanitizeUpstreamError(upstreamResp.status, retryAfter)
        if (err.code === "AUTH_INVALID" || err.code === "ROUTE_FORBIDDEN") {
          abortAllActiveAttempts(err.code)
          options.onTerminalTurnAbort?.(err.code)
        } else if (err.status === 429 || err.status >= 500) {
          recordRetryableFailure()
        }
        return jsonBridgeErrorResponse(err.status, err.code, err.message, err.retryAfter)
      }

      if (!upstreamResp.body) {
        activeAttempts.delete(attempt)
        request.signal.removeEventListener("abort", onClientAbort)
        markAttemptUncertain(ledger, attempt)
        return jsonBridgeErrorResponse(502, "GATEWAY_ERROR", "Upstream returned empty stream body")
      }

      // 8. Incremental SSE stream relay with 16 MiB ceiling, 30 s idle deadline, accounting & [DONE]
      attempt.status = "streaming"
      const reader = upstreamResp.body.getReader()
      const encoder = new TextEncoder()
      const decoder = new TextDecoder("utf-8", { fatal: false })
      let sseBuffer = ""
      let sawDone = false
      let lastUsage: ValidatedUsage | null = null
      let streamClosed = false

      const stream = new ReadableStream<Uint8Array>({
        async start(controller) {
          const emitSseErrorAndClose = (code: BridgeErrorCode, message: string): void => {
            if (streamClosed) return
            streamClosed = true
            markAttemptUncertain(ledger, attempt)
            controller.enqueue(encoder.encode(`data: ${JSON.stringify({ error: { code, message } })}\n\n`))
            controller.close()
          }

          try {
            while (!attempt.abortController.signal.aborted) {
              const chunk = await readWithIdleTimeout(reader, clock, SSE_IDLE_TIMEOUT_MS, attempt.abortController.signal)
              if (chunk.done) break
              if (chunk.value === undefined) continue
              sseBuffer += decoder.decode(chunk.value, { stream: true })
              if (Buffer.byteLength(sseBuffer, "utf8") > MAX_SSE_EVENT_BYTES) {
                emitSseErrorAndClose("PAYLOAD_TOO_LARGE", "SSE event exceeded 16 MiB")
                return
              }

              let splitIdx = findSseBoundary(sseBuffer)
              while (splitIdx !== null) {
                const rawEvent = sseBuffer.slice(0, splitIdx.index)
                sseBuffer = sseBuffer.slice(splitIdx.index + splitIdx.len)
                splitIdx = findSseBoundary(sseBuffer)

                const dataLines: Array<string> = []
                for (const line of rawEvent.split(/\r?\n/)) {
                  if (line.startsWith("data:")) {
                    dataLines.push(line.slice("data:".length).trimStart())
                  }
                }
                if (dataLines.length === 0) continue
                const dataPayload = dataLines.join("\n").trim()
                if (dataPayload === "[DONE]") {
                  sawDone = true
                  controller.enqueue(encoder.encode("data: [DONE]\n\n"))
                  break
                }
                let parsedEvent: unknown
                try {
                  parsedEvent = JSON.parse(dataPayload)
                } catch {
                  emitSseErrorAndClose("GATEWAY_ERROR", "Malformed SSE event from gateway")
                  return
                }
                if (!isPlainObject(parsedEvent)) {
                  emitSseErrorAndClose("GATEWAY_ERROR", "Invalid SSE event shape")
                  return
                }
                if (parsedEvent.error !== undefined) {
                  emitSseErrorAndClose("GATEWAY_ERROR", "Gateway reported stream error")
                  return
                }
                if (options.realWorkerTextOnly && Array.isArray(parsedEvent.choices)) {
                  const hasTool = parsedEvent.choices.some(
                    (c) => isPlainObject(c) && isPlainObject(c.delta) && c.delta.tool_calls !== undefined,
                  )
                  if (hasTool) {
                    emitSseErrorAndClose("ROUTE_FORBIDDEN", "Tool deltas are forbidden in real-worker text fixture")
                    return
                  }
                }
                if (parsedEvent.usage !== undefined && parsedEvent.usage !== null) {
                  const validated = validateChatUsage(parsedEvent.usage)
                  if (validated === null) {
                    emitSseErrorAndClose("GATEWAY_ERROR", "Invalid usage metrics from gateway")
                    return
                  }
                  lastUsage = validated
                }
                controller.enqueue(encoder.encode(`data: ${JSON.stringify(parsedEvent)}\n\n`))
              }

              if (sawDone) break
            }

            if (attempt.abortController.signal.aborted) {
              emitSseErrorAndClose("GRANT_REVOKED", "Inference stream cancelled")
              return
            }
            if (!sawDone || lastUsage === null) {
              emitSseErrorAndClose("GATEWAY_ERROR", "Upstream stream ended without usage and [DONE]")
              recordRetryableFailure()
              return
            }

            reconcileAttemptUsage(ledger, attempt, lastUsage)
            resetRetryTracking()
            streamClosed = true
            controller.close()
          } catch (error: unknown) {
            const code: BridgeErrorCode =
              error instanceof FreehandBridgeError ? error.code : "GATEWAY_ERROR"
            emitSseErrorAndClose(code, "Upstream stream interrupted")
            if (!attempt.abortController.signal.aborted && code !== "UNCERTAIN_SPEND") {
              recordRetryableFailure()
            }
          } finally {
            activeAttempts.delete(attempt)
            request.signal.removeEventListener("abort", onClientAbort)
            try {
              await reader.cancel()
            } catch (error: unknown) {
              void error
            }
          }
        },
        async cancel() {
          if (!attempt.abortController.signal.aborted) {
            abortedRequestsCount += 1
            attempt.abortController.abort("DOWNSTREAM_CANCELLED")
          }
          try {
            await reader.cancel()
          } catch (error: unknown) {
            void error
          }
        },
      })

      return new Response(stream, {
        status: 200,
        headers: {
          "Content-Type": "text/event-stream; charset=utf-8",
          "Cache-Control": "no-cache",
        },
      })
    },
  })

  return {
    url: `http://127.0.0.1:${server.port}`,
    port: server.port ?? 0,
    grant,
    ledger,
    activateRun: (runId: string) => {
      if (grant.status === "issued") {
        grant.activeRunId = runId
        grant.status = "active"
      }
    },
    repinModel: (params) => {
      if (closed || grant.status === "revoked") {
        throw new FreehandBridgeError(403, "GRANT_REVOKED", "Worker grant has been revoked")
      }
      if (typeof params.pinnedModel !== "string" || params.pinnedModel.trim().length === 0 || params.pinnedModel.length > 200) {
        throw new FreehandBridgeError(400, "INVALID_REQUEST", "Repin model must be a bounded non-empty string")
      }
      const nextModel = params.pinnedModel.trim()
      const nextSnapshot = freezePricingAndLimitsSnapshot(params.snapshot, {
        pinnedModel: nextModel,
        providerId: ledger.snapshot.providerId,
      })
      if (nextSnapshot.providerId !== ledger.snapshot.providerId) {
        throw new FreehandBridgeError(403, "MODEL_LIMITS_INVALID", "Provider identity cannot change during a run")
      }
      const nonce = new Uint8Array(randomBytes(32))
      const expiresAt = clock.now() + GRANT_TTL_MS
      const bearerToken = computeGrantBearer(options.hostSessionSecret, {
        generation: grant.generation,
        nonce,
        connectionId: grant.connectionId,
        pinnedModel: nextModel,
        expiresAt,
      })
      grant.nonce = nonce
      grant.pinnedModel = nextModel
      grant.expiresAt = expiresAt
      grant.bearerToken = bearerToken
      ledger.snapshot = nextSnapshot
      return bearerToken
    },
    revoke: (reasonCode: BridgeErrorCode = "GRANT_REVOKED") => {
      grant.status = "revoked"
      grant.activeRunId = null
      abortAllActiveAttempts(reasonCode)
    },
    abortActiveTurn: (reasonCode: BridgeErrorCode = "GRANT_REVOKED") => {
      abortAllActiveAttempts(reasonCode)
    },
    bindActiveAttemptAbort: (abortFn: () => void) => {
      boundAbortCallbacks.add(abortFn)
      return () => {
        boundAbortCallbacks.delete(abortFn)
      }
    },
    getActiveRequestAbortCount: () => abortedRequestsCount,
    close: async () => {
      if (closed) return
      closed = true
      grant.status = "revoked"
      grant.activeRunId = null
      abortAllActiveAttempts("GRANT_REVOKED")
      boundAbortCallbacks.clear()
      await server.stop(true)
    },
  }
}

function releaseNonStreamedCostReservation(ledger: RunLedger, attempt: AttemptRecord): void {
  if (attempt.status !== "dispatched") return
  ledger.reserved = {
    ...ledger.reserved,
    tokens: Math.max(0, ledger.reserved.tokens - attempt.reservation.tokens),
    cost: Math.max(0, ledger.reserved.cost - attempt.reservation.cost),
  }
  attempt.status = "released"
}

function findSseBoundary(buf: string): { readonly index: number; readonly len: number } | null {
  const crlf = buf.indexOf("\r\n\r\n")
  const lf = buf.indexOf("\n\n")
  if (crlf === -1 && lf === -1) return null
  if (crlf === -1) return { index: lf, len: 2 }
  if (lf === -1) return { index: crlf, len: 4 }
  return crlf < lf ? { index: crlf, len: 4 } : { index: lf, len: 2 }
}

interface ByteStreamReader {
  read(): Promise<{ readonly done: boolean; readonly value?: Uint8Array }>
}

async function readWithIdleTimeout(
  reader: ByteStreamReader,
  clock: HarnessClock,
  timeoutMs: number,
  signal: AbortSignal,
): Promise<{ readonly done: boolean; readonly value?: Uint8Array }> {
  if (signal.aborted) {
    throw new FreehandBridgeError(499, "GRANT_REVOKED", "Aborted")
  }
  return new Promise((resolveRead, rejectRead) => {
    let settled = false
    const onAbort = (): void => {
      if (settled) return
      settled = true
      clock.clearTimeout(timer)
      rejectRead(new FreehandBridgeError(499, "GRANT_REVOKED", "Aborted during SSE read"))
    }
    const timer = clock.setTimeout(() => {
      if (settled) return
      settled = true
      signal.removeEventListener("abort", onAbort)
      rejectRead(new FreehandBridgeError(504, "GATEWAY_TIMEOUT", "SSE stream idle timeout exceeded 30 s"))
    }, timeoutMs)

    signal.addEventListener("abort", onAbort, { once: true })
    void (async () => {
      try {
        const res = await reader.read()
        if (settled) return
        settled = true
        clock.clearTimeout(timer)
        signal.removeEventListener("abort", onAbort)
        resolveRead(res)
      } catch (err: unknown) {
        if (settled) return
        settled = true
        clock.clearTimeout(timer)
        signal.removeEventListener("abort", onAbort)
        rejectRead(err)
      }
    })()
  })
}

export interface RelayReadyInfo {
  readonly port: number
  readonly pid: number
  readonly processGroup: number
  readonly wslBootId: string
}

export interface RelayProcessHandle {
  readonly stdin: Writable
  readonly stdout: Readable
  readonly stderr: Readable
  readonly exitPromise: Promise<{ readonly code: number | null; readonly signal: string | null }>
}

export interface HostRelaySession {
  readonly ready: RelayReadyInfo
  close(): Promise<void>
}

export function encodeRelayRecord(record: Record<string, unknown>): Buffer {
  const json = Buffer.from(JSON.stringify(record), "utf8")
  if (json.byteLength > MAX_RELAY_RECORD_BYTES) {
    throw new FreehandBridgeError(502, "RELAY_ERROR", `Relay frame exceeds ${MAX_RELAY_RECORD_BYTES} bytes`)
  }
  const buf = Buffer.allocUnsafe(4 + json.byteLength)
  buf.writeUInt32BE(json.byteLength, 0)
  json.copy(buf, 4)
  return buf
}

/**
 * Supervises loopback_relay.py over stdio pipes, validates relay v1 framing,
 * strips worker-supplied session headers, injects X-OpenAgent-Session only on
 * the fixed host-to-bridge hop, and aborts active exchanges out-of-band.
 */
const TOOL_BRIDGE_PROXY_PREFIX = "/openagent/tool"

const isChatRelayTarget = (target: string): boolean => target === "/chat/completions"

const isSafeRelayTarget = (target: string): boolean =>
  target.startsWith("/") &&
  !target.startsWith("//") &&
  !target.includes("..") &&
  !target.includes("\\") &&
  !target.includes("://")

export async function startHostRelayAdapter(options: {
  readonly bridge: InferenceBridgeHandle
  readonly hostSessionSecret: string
  readonly relayProcess: RelayProcessHandle
  readonly toolBridgeUrl?: string
  readonly fetchImpl?: typeof globalThis.fetch
  readonly startupTimeoutMs?: number
  readonly clock?: HarnessClock
  readonly onRelayFault?: (err: FreehandBridgeError) => void
}): Promise<HostRelaySession> {
  const clock = options.clock ?? defaultClock
  const fetchImpl = options.fetchImpl ?? globalThis.fetch
  const { stdin, stdout } = options.relayProcess

  const resolveUpstreamUrl = (target: string): string | undefined => {
    if (!isSafeRelayTarget(target)) return undefined
    if (isChatRelayTarget(target)) return `${options.bridge.url}${target}`
    if (
      target.startsWith(`${TOOL_BRIDGE_PROXY_PREFIX}/`) &&
      options.toolBridgeUrl !== undefined
    ) {
      return `${options.toolBridgeUrl}${target}`
    }
    return undefined
  }
  let closed = false
  let readyResolved = false
  let buffer = Buffer.alloc(0)
  let currentExchange:
    | {
        readonly requestId: number
        readonly method: string
        readonly target: string
        readonly headers: Record<string, string>
        readonly bodyChunks: Array<Buffer>
        readonly abortController: AbortController
      }
    | null = null

  const writeRelay = (record: Record<string, unknown>): void => {
    if (closed || stdin.writableEnded || stdin.destroyed) return
    stdin.write(encodeRelayRecord(record))
  }

  let resolveReady!: (info: RelayReadyInfo) => void
  let rejectReady!: (err: unknown) => void
  const readyPromise = new Promise<RelayReadyInfo>((res, rej) => {
    resolveReady = res
    rejectReady = rej
  })

  const readyTimer = clock.setTimeout(() => {
    if (!readyResolved) {
      rejectReady(new FreehandBridgeError(504, "RELAY_ERROR", "Timed out waiting for relay ready frame"))
    }
  }, options.startupTimeoutMs ?? 10_000)

  const dispatchExchange = async (ex: NonNullable<typeof currentExchange>): Promise<void> => {
    const upstreamUrl = resolveUpstreamUrl(ex.target)
    if (upstreamUrl === undefined) {
      writeRelay({
        version: RELAY_PROTOCOL_VERSION,
        kind: "error",
        requestId: ex.requestId,
        status: 403,
        code: "ROUTE_FORBIDDEN",
      })
      currentExchange = null
      return
    }
    const cleanHeaders = new Headers()
    for (const [hk, hv] of Object.entries(ex.headers)) {
      const low = hk.toLowerCase()
      if (low === "x-openagent-session" || low === "content-length" || low === "host") continue
      if (low === "authorization" || low === "content-type" || low === "accept") {
        cleanHeaders.set(low, hv)
      }
    }
    cleanHeaders.set("X-OpenAgent-Session", options.hostSessionSecret)

    const unbindAbort = isChatRelayTarget(ex.target)
      ? options.bridge.bindActiveAttemptAbort(() => {
          ex.abortController.abort("TURN_ABORTED")
        })
      : (): void => undefined

    try {
      const resp = await fetchImpl(upstreamUrl, {
        method: ex.method,
        headers: cleanHeaders,
        body: Buffer.concat(ex.bodyChunks),
        signal: ex.abortController.signal,
        redirect: "error",
      })
      const respHeaders: Record<string, string> = {}
      const ct = resp.headers.get("content-type")
      const ra = resp.headers.get("retry-after")
      if (ct !== null) respHeaders["content-type"] = ct
      if (ra !== null) respHeaders["retry-after"] = ra

      writeRelay({
        version: RELAY_PROTOCOL_VERSION,
        kind: "head",
        requestId: ex.requestId,
        status: resp.status,
        headers: respHeaders,
      })

      if (resp.body) {
        const reader = resp.body.getReader()
        try {
          while (!closed && !ex.abortController.signal.aborted) {
            const part = await reader.read()
            if (part.done) break
            if (part.value && part.value.byteLength > 0) {
              for (let offset = 0; offset < part.value.byteLength; offset += MAX_RELAY_CHUNK_BYTES) {
                const slice = part.value.subarray(offset, offset + MAX_RELAY_CHUNK_BYTES)
                writeRelay({
                  version: RELAY_PROTOCOL_VERSION,
                  kind: "data",
                  requestId: ex.requestId,
                  chunkBase64: Buffer.from(slice).toString("base64"),
                })
              }
            }
          }
        } finally {
          try {
            await reader.cancel()
          } catch (error: unknown) {
            void error
          }
        }
      }
      writeRelay({
        version: RELAY_PROTOCOL_VERSION,
        kind: "end",
        requestId: ex.requestId,
      })
    } catch {
      if (!closed) {
        writeRelay({
          version: RELAY_PROTOCOL_VERSION,
          kind: "error",
          requestId: ex.requestId,
          status: 502,
          code: "RELAY_ERROR",
        })
      }
    } finally {
      unbindAbort()
      if (currentExchange?.requestId === ex.requestId) {
        currentExchange = null
      }
    }
  }

  const handleRecord = (rec: Record<string, unknown>): void => {
    if (rec.version !== RELAY_PROTOCOL_VERSION) {
      throw new FreehandBridgeError(502, "RELAY_ERROR", `Unsupported relay version: ${String(rec.version)}`)
    }
    const kind = rec.kind
    if (kind === "ready") {
      if (readyResolved) {
        throw new FreehandBridgeError(502, "RELAY_ERROR", "Duplicate relay ready frame")
      }
      if (
        typeof rec.port !== "number" ||
        !Number.isInteger(rec.port) ||
        rec.port <= 0 ||
        typeof rec.pid !== "number" ||
        typeof rec.processGroup !== "number" ||
        typeof rec.wslBootId !== "string"
      ) {
        throw new FreehandBridgeError(502, "RELAY_ERROR", "Malformed relay ready frame")
      }
      readyResolved = true
      clock.clearTimeout(readyTimer)
      resolveReady({
        port: rec.port,
        pid: rec.pid,
        processGroup: rec.processGroup,
        wslBootId: rec.wslBootId,
      })
      return
    }

    const requestId = rec.requestId
    if (typeof requestId !== "number" || !Number.isInteger(requestId) || requestId < 1) {
      throw new FreehandBridgeError(502, "RELAY_ERROR", "Invalid relay requestId")
    }

    if (kind === "open") {
      if (currentExchange !== null) {
        throw new FreehandBridgeError(502, "RELAY_ERROR", "Concurrent relay open rejected")
      }
      if (typeof rec.method !== "string" || typeof rec.target !== "string" || !isPlainObject(rec.headers)) {
        throw new FreehandBridgeError(502, "RELAY_ERROR", "Invalid relay open frame")
      }
      const headers: Record<string, string> = {}
      for (const [k, v] of Object.entries(rec.headers)) {
        if (typeof v === "string") headers[k] = v
      }
      currentExchange = {
        requestId,
        method: rec.method,
        target: rec.target,
        headers,
        bodyChunks: [],
        abortController: new AbortController(),
      }
    } else if (kind === "data") {
      if (currentExchange === null || currentExchange.requestId !== requestId || typeof rec.chunkBase64 !== "string") {
        throw new FreehandBridgeError(502, "RELAY_ERROR", "Invalid relay data transition")
      }
      const chunk = Buffer.from(rec.chunkBase64, "base64")
      if (chunk.byteLength > MAX_RELAY_CHUNK_BYTES) {
        throw new FreehandBridgeError(502, "RELAY_ERROR", "Relay chunk exceeds 64 KiB")
      }
      currentExchange.bodyChunks.push(chunk)
    } else if (kind === "end") {
      if (currentExchange === null || currentExchange.requestId !== requestId) {
        throw new FreehandBridgeError(502, "RELAY_ERROR", "Invalid relay end transition")
      }
      void dispatchExchange(currentExchange)
    } else if (kind === "cancel") {
      if (currentExchange !== null && currentExchange.requestId === requestId) {
        currentExchange.abortController.abort("RELAY_CANCEL")
        if (isChatRelayTarget(currentExchange.target)) {
          options.bridge.abortActiveTurn("GRANT_REVOKED")
        }
      }
    } else {
      throw new FreehandBridgeError(502, "RELAY_ERROR", `Unknown relay record kind: ${String(kind)}`)
    }
  }

  const failRelay = (err: FreehandBridgeError): void => {
    if (closed) return
    closed = true
    clock.clearTimeout(readyTimer)
    if (!readyResolved) {
      rejectReady(err)
    }
    currentExchange?.abortController.abort(err.code)
    options.bridge.revoke("GRANT_REVOKED")
    options.onRelayFault?.(err)
  }

  stdout.on("data", (chunk: Buffer | string) => {
    if (closed) return
    const next = typeof chunk === "string" ? Buffer.from(chunk, "utf8") : chunk
    buffer = Buffer.concat([buffer, next])
    try {
      while (buffer.byteLength >= 4) {
        const len = buffer.readUInt32BE(0)
        if (len <= 0 || len > MAX_RELAY_RECORD_BYTES) {
          failRelay(new FreehandBridgeError(502, "RELAY_ERROR", `Invalid relay record length: ${len}`))
          return
        }
        if (buffer.byteLength < 4 + len) break
        const payload = buffer.subarray(4, 4 + len)
        buffer = buffer.subarray(4 + len)
        const parsed = JSON.parse(payload.toString("utf8")) as unknown
        if (!isPlainObject(parsed)) {
          failRelay(new FreehandBridgeError(502, "RELAY_ERROR", "Relay payload must be an object"))
          return
        }
        handleRecord(parsed)
      }
    } catch (error: unknown) {
      failRelay(
        error instanceof FreehandBridgeError
          ? error
          : new FreehandBridgeError(502, "RELAY_ERROR", "Relay protocol failure", { cause: error }),
      )
    }
  })

  stdout.on("end", () => {
    if (!closed) {
      failRelay(new FreehandBridgeError(502, "RELAY_ERROR", "Relay stdout closed unexpectedly"))
    }
  })
  stdout.on("error", (err) => {
    failRelay(new FreehandBridgeError(502, "RELAY_ERROR", "Relay stdout error", { cause: err }))
  })
  stdin.on("error", (err) => {
    failRelay(new FreehandBridgeError(502, "RELAY_ERROR", "Relay stdin error", { cause: err }))
  })

  const ready = await readyPromise

  return {
    ready,
    close: async () => {
      if (closed) return
      closed = true
      clock.clearTimeout(readyTimer)
      currentExchange?.abortController.abort("RELAY_CLOSED")
      try {
        stdin.end()
      } catch (error: unknown) {
        void error
      }
      await options.relayProcess.exitPromise.catch(() => undefined)
    },
  }
}

export function spawnWslRelayProcess(options: {
  readonly wslExe: string
  readonly distro: string
  readonly user: string
  readonly linuxInterpreter: string
  readonly relayScriptWslPath: string
}): RelayProcessHandle {
  const child = spawn(
    options.wslExe,
    [
      "-d",
      options.distro,
      "-u",
      options.user,
      "--exec",
      "/usr/bin/env",
      "-i",
      options.linuxInterpreter,
      "-I",
      options.relayScriptWslPath,
    ],
    {
      windowsHide: true,
      shell: false,
      stdio: ["pipe", "pipe", "pipe"],
    },
  )
  if (!child.stdin || !child.stdout || !child.stderr) {
    throw new FreehandBridgeError(502, "RELAY_ERROR", "Failed opening relay stdio pipes")
  }
  const exitPromise = new Promise<{ readonly code: number | null; readonly signal: string | null }>((res) => {
    child.once("exit", (code, sig) => res({ code, signal: sig ?? null }))
  })
  return {
    stdin: child.stdin,
    stdout: child.stdout,
    stderr: child.stderr,
    exitPromise,
  }
}
