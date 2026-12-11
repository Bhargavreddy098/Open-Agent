import { Cause, Runtime } from "effect"
import type { AssistantMessage } from "./message.ts"
import type { Finish, Usage } from "./stream-event.ts"

export interface AIPartialResponse {
  readonly message: AssistantMessage
  readonly usage?: Usage
  readonly finish: Finish
}

export class UnsupportedOperation extends Error {
  readonly _tag = "UnsupportedOperation" as const
  readonly operation?: string

  constructor(init: { readonly message: string; readonly operation?: string }) {
    super(init.message)
    this.name = "UnsupportedOperation"
    if (init.operation !== undefined) {
      this.operation = init.operation
    }
  }
}

export class InvalidRequest extends Error {
  readonly _tag = "InvalidRequest" as const
  readonly parameter?: string
  readonly status?: number
  readonly code?: string

  constructor(init: {
    readonly message: string
    readonly parameter?: string
    readonly status?: number
    readonly code?: string
  }) {
    super(init.message)
    this.name = "InvalidRequest"
    if (init.parameter !== undefined) {
      this.parameter = init.parameter
    }
    if (init.status !== undefined) {
      this.status = init.status
    }
    if (init.code !== undefined) {
      this.code = init.code
    }
  }
}

export class ContentPolicyError extends Error {
  readonly _tag = "ContentPolicyError" as const
  readonly status?: number
  readonly code?: string

  constructor(init: { readonly message: string; readonly status?: number; readonly code?: string }) {
    super(init.message)
    this.name = "ContentPolicyError"
    if (init.status !== undefined) {
      this.status = init.status
    }
    if (init.code !== undefined) {
      this.code = init.code
    }
  }
}

export type AIErrorDetails =
  | { readonly kind: "rate-limit"; readonly status?: number; readonly code?: string; readonly retryAfterMs?: number }
  | { readonly kind: "quota-exceeded"; readonly status?: number; readonly code?: string; readonly retryAfterMs?: number }
  | { readonly kind: "context-overflow"; readonly status?: number; readonly code?: string }
  | { readonly kind: "payload-too-large"; readonly status?: number; readonly code?: string }
  | { readonly kind: "invalid-reasoning"; readonly status?: number; readonly code?: string }
  | { readonly kind: "invalid-request"; readonly status?: number; readonly code?: string; readonly parameter?: string }
  | { readonly kind: "auth"; readonly status?: number; readonly code?: string }
  | { readonly kind: "content-filter"; readonly status?: number; readonly code?: string }
  | { readonly kind: "provider"; readonly status?: number; readonly code?: string; readonly retryAfterMs?: number }
  | { readonly kind: "timeout"; readonly timeoutMs?: number }
  | { readonly kind: "network"; readonly code?: string }
  | { readonly kind: "unsupported"; readonly operation?: string }

export type AIErrorKind = AIErrorDetails["kind"]

const RETRYABLE_KINDS: ReadonlySet<AIErrorKind> = new Set([
  "rate-limit",
  "provider",
  "timeout",
  "network",
])

export const defaultIsRetryable = (kind: AIErrorKind): boolean => RETRYABLE_KINDS.has(kind)

const detailsFromReason = (reason: unknown): { details: AIErrorDetails; message?: string; isRetryable?: boolean } => {
  if (reason instanceof UnsupportedOperation) {
    return {
      details: {
        kind: "unsupported",
        ...(reason.operation !== undefined ? { operation: reason.operation } : {}),
      },
      message: reason.message,
      isRetryable: false,
    }
  }
  if (reason instanceof InvalidRequest) {
    return {
      details: {
        kind: "invalid-request",
        ...(reason.status !== undefined ? { status: reason.status } : {}),
        ...(reason.code !== undefined ? { code: reason.code } : {}),
        ...(reason.parameter !== undefined ? { parameter: reason.parameter } : {}),
      },
      message: reason.message,
      isRetryable: false,
    }
  }
  if (reason instanceof ContentPolicyError) {
    return {
      details: {
        kind: "content-filter",
        ...(reason.status !== undefined ? { status: reason.status } : {}),
        ...(reason.code !== undefined ? { code: reason.code } : {}),
      },
      message: reason.message,
      isRetryable: false,
    }
  }
  if (reason instanceof Error) {
    if (reason.name === "AbortError") {
      return {
        details: { kind: "network", code: "ABORT_ERR" },
        message: reason.message || "Request aborted",
        isRetryable: false,
      }
    }
    const errWithCode = reason as Error & { readonly code?: unknown }
    if (typeof errWithCode.code === "string") {
      return {
        details: { kind: "network", code: errWithCode.code },
        message: reason.message,
      }
    }
    return {
      details: { kind: "provider" },
      message: reason.message,
    }
  }
  return {
    details: { kind: "provider" },
    message: typeof reason === "string" ? reason : "Unknown AI error",
  }
}

export interface AIErrorInit {
  readonly details?: AIErrorDetails
  readonly message?: string
  readonly isRetryable?: boolean
  readonly reason?: unknown
  readonly cause?: unknown
  readonly partial?: AIPartialResponse
}

export class AIError extends Error {
  readonly _tag = "AIError" as const
  readonly details: AIErrorDetails
  readonly isRetryable: boolean
  readonly status?: number
  readonly code?: string
  readonly retryAfterMs?: number
  readonly reason: unknown
  readonly partial?: AIPartialResponse

  constructor(init: AIErrorInit) {
    const inferred = init.details !== undefined ? undefined : detailsFromReason(init.reason)
    const details = init.details ?? inferred?.details ?? { kind: "provider" }
    const resolvedMessage =
      init.message ??
      inferred?.message ??
      (init.reason instanceof Error ? init.reason.message : `AIError (${details.kind})`)

    super(resolvedMessage, init.cause !== undefined ? { cause: init.cause } : init.reason !== undefined ? { cause: init.reason } : undefined)
    this.name = "AIError"
    this.details = details
    this.isRetryable = init.isRetryable ?? inferred?.isRetryable ?? defaultIsRetryable(details.kind)
    this.reason = init.reason ?? init.cause ?? details
    if (init.partial !== undefined) {
      this.partial = init.partial
    }

    if ("status" in details && details.status !== undefined) {
      this.status = details.status
    }
    if ("code" in details && details.code !== undefined) {
      this.code = details.code
    }
    if ("retryAfterMs" in details && details.retryAfterMs !== undefined) {
      this.retryAfterMs = details.retryAfterMs
    }
  }

  toJSON(): Record<string, unknown> {
    return {
      name: this.name,
      message: this.message,
      details: this.details,
      isRetryable: this.isRetryable,
      ...(this.status !== undefined ? { status: this.status } : {}),
      ...(this.code !== undefined ? { code: this.code } : {}),
      ...(this.retryAfterMs !== undefined ? { retryAfterMs: this.retryAfterMs } : {}),
      ...(this.partial !== undefined ? { partial: this.partial } : {}),
    }
  }
}

export const parseRetryAfterMs = (headerValue: string | null | undefined): number | undefined => {
  if (!headerValue) {
    return undefined
  }
  const trimmed = headerValue.trim()
  const seconds = Number(trimmed)
  if (Number.isFinite(seconds) && seconds >= 0) {
    return Math.round(seconds * 1000)
  }
  const timestamp = Date.parse(trimmed)
  if (Number.isFinite(timestamp)) {
    return Math.max(0, timestamp - Date.now())
  }
  return undefined
}

export interface HttpErrorContext {
  readonly status: number
  readonly message?: string
  readonly code?: string
  readonly parameter?: string
  readonly retryAfterHeader?: string | null
  readonly body?: unknown
}

export const normalizeHttpError = (ctx: HttpErrorContext): AIError => {
  const retryAfterMs = parseRetryAfterMs(ctx.retryAfterHeader)
  const lowerMsg = (ctx.message ?? "").toLowerCase()
  const lowerCode = (ctx.code ?? "").toLowerCase()

  let details: AIErrorDetails
  if (ctx.status === 401 || ctx.status === 403) {
    details = {
      kind: "auth",
      status: ctx.status,
      ...(ctx.code !== undefined ? { code: ctx.code } : {}),
    }
  } else if (ctx.status === 413) {
    details = {
      kind: "payload-too-large",
      status: ctx.status,
      ...(ctx.code !== undefined ? { code: ctx.code } : {}),
    }
  } else if (ctx.status === 429) {
    if (lowerCode.includes("quota") || lowerMsg.includes("insufficient_quota")) {
      details = {
        kind: "quota-exceeded",
        status: ctx.status,
        ...(ctx.code !== undefined ? { code: ctx.code } : {}),
        ...(retryAfterMs !== undefined ? { retryAfterMs } : {}),
      }
    } else {
      details = {
        kind: "rate-limit",
        status: ctx.status,
        ...(ctx.code !== undefined ? { code: ctx.code } : {}),
        ...(retryAfterMs !== undefined ? { retryAfterMs } : {}),
      }
    }
  } else if (ctx.status === 400 || ctx.status === 422) {
    if (lowerCode.includes("context") || lowerMsg.includes("context length") || lowerMsg.includes("maximum context")) {
      details = {
        kind: "context-overflow",
        status: ctx.status,
        ...(ctx.code !== undefined ? { code: ctx.code } : {}),
      }
    } else if (lowerMsg.includes("thinking") || lowerCode.includes("reasoning")) {
      details = {
        kind: "invalid-reasoning",
        status: ctx.status,
        ...(ctx.code !== undefined ? { code: ctx.code } : {}),
      }
    } else if (lowerCode.includes("content_policy") || lowerCode.includes("safety")) {
      details = {
        kind: "content-filter",
        status: ctx.status,
        ...(ctx.code !== undefined ? { code: ctx.code } : {}),
      }
    } else {
      details = {
        kind: "invalid-request",
        status: ctx.status,
        ...(ctx.code !== undefined ? { code: ctx.code } : {}),
        ...(ctx.parameter !== undefined ? { parameter: ctx.parameter } : {}),
      }
    }
  } else {
    details = {
      kind: "provider",
      status: ctx.status,
      ...(ctx.code !== undefined ? { code: ctx.code } : {}),
      ...(retryAfterMs !== undefined ? { retryAfterMs } : {}),
    }
  }

  return new AIError({
    details,
    message: ctx.message ?? `HTTP ${ctx.status} error`,
    reason: ctx.body ?? { status: ctx.status, code: ctx.code, message: ctx.message },
  })
}

export const toAIError = (error: unknown, fallbackMessage = "AI execution failed"): AIError => {
  if (error instanceof AIError) {
    return error
  }
  if (Cause.isCause(error)) {
    const squashed = Cause.squash(error)
    if (squashed instanceof AIError) {
      return squashed
    }
    return toAIError(squashed, fallbackMessage)
  }
  if (error instanceof UnsupportedOperation || error instanceof InvalidRequest || error instanceof ContentPolicyError) {
    return new AIError({ reason: error, cause: error })
  }
  if (Runtime.isFiberFailure(error)) {
    return toAIError(error[Runtime.FiberFailureCauseId], fallbackMessage)
  }
  if (error instanceof Error) {
    const errTag = (error as unknown as { readonly _tag?: unknown })._tag
    if (error.name === "AbortError" || errTag === "InterruptedException") {
      return new AIError({
        details: { kind: "network", code: "ABORT_ERR" },
        message: error.message || "Operation aborted",
        isRetryable: false,
        reason: error,
        cause: error,
      })
    }
    const tagged = error as Error & { readonly _tag?: unknown; readonly cause?: unknown; readonly error?: unknown }
    if (tagged._tag === "FiberFailure") {
      const inner = tagged.cause ?? tagged.error
      if (inner !== undefined) {
        return toAIError(inner, fallbackMessage)
      }
    }
    if (error instanceof TypeError || "code" in error) {
      const codeValue = (error as unknown as { readonly code?: unknown }).code
      const code = typeof codeValue === "string" ? codeValue : undefined
      return new AIError({
        details: {
          kind: "network",
          ...(code !== undefined ? { code } : {}),
        },
        message: error.message || fallbackMessage,
        reason: error,
        cause: error,
      })
    }
    return new AIError({
      details: { kind: "provider" },
      message: error.message || fallbackMessage,
      reason: error,
      cause: error,
    })
  }
  return new AIError({
    details: { kind: "provider" },
    message: typeof error === "string" ? error : fallbackMessage,
    reason: error,
    cause: error,
  })
}
