import { AIError, normalizeHttpError, parseRetryAfterMs, type AIErrorDetails } from "../../core/errors.ts"

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value)

interface ExtractedProviderError {
  readonly message?: string
  readonly code?: string
  readonly type?: string
  readonly param?: string
  readonly status?: string | number
}

const extractProviderError = (body: unknown): ExtractedProviderError => {
  if (!isRecord(body)) {
    return typeof body === "string" ? { message: body } : {}
  }

  const inner = isRecord(body.error) ? body.error : body
  const message = typeof inner.message === "string" ? inner.message : undefined
  const code =
    typeof inner.code === "string"
      ? inner.code
      : typeof inner.code === "number"
        ? String(inner.code)
        : typeof inner.type === "string"
          ? inner.type
          : undefined
  const type = typeof inner.type === "string" ? inner.type : undefined
  const param = typeof inner.param === "string" ? inner.param : undefined
  const status =
    typeof inner.status === "string" || typeof inner.status === "number"
      ? inner.status
      : undefined

  return {
    ...(message !== undefined ? { message } : {}),
    ...(code !== undefined ? { code } : {}),
    ...(type !== undefined ? { type } : {}),
    ...(param !== undefined ? { param } : {}),
    ...(status !== undefined ? { status } : {}),
  }
}

const isAnthropicInvalidSignature = (message: string | undefined): boolean => {
  if (!message) {
    return false
  }
  const lower = message.toLowerCase()
  return (
    (lower.includes("signature") && lower.includes("thinking")) ||
    lower.includes("invalid `signature` in `thinking` block")
  )
}

const isContextOverflowText = (message: string | undefined, code: string | undefined): boolean => {
  const m = (message ?? "").toLowerCase()
  const c = (code ?? "").toLowerCase()
  return (
    c.includes("context") ||
    c.includes("too_many_tokens") ||
    m.includes("context length") ||
    m.includes("maximum context") ||
    m.includes("prompt is too long") ||
    m.includes("token count exceeds") ||
    m.includes("exceeds the maximum number of tokens")
  )
}

const isQuotaExceededText = (message: string | undefined, code: string | undefined): boolean => {
  const m = (message ?? "").toLowerCase()
  const c = (code ?? "").toLowerCase()
  return c.includes("quota") || m.includes("insufficient_quota") || m.includes("quota exceeded")
}

export const normalizeProviderHttpError = async (
  response: Response,
  providerHint?: "openai" | "anthropic" | "google",
): Promise<AIError> => {
  let rawText = ""
  try {
    rawText = await response.text()
  } catch (readErr: unknown) {
    // Unreadable error body falls back to HTTP status text without masking the HTTP failure
    void readErr
  }
  let body: unknown = rawText
  if (rawText.length > 0) {
    try {
      body = JSON.parse(rawText) as unknown
    } catch (parseErr: unknown) {
      // Non-JSON error bodies remain raw text for HTTP status/message fallback
      void parseErr
      body = rawText
    }
  }

  const extracted = extractProviderError(body)
  const retryAfterHeader = response.headers.get("retry-after")
  const retryAfterMs = parseRetryAfterMs(retryAfterHeader)
  const message = extracted.message ?? (rawText.length > 0 ? rawText : `HTTP ${response.status} error`)
  const code = extracted.code ?? (typeof extracted.status === "string" ? extracted.status : undefined)

  if (isAnthropicInvalidSignature(message)) {
    return new AIError({
      details: {
        kind: "invalid-reasoning",
        status: response.status,
        ...(code !== undefined ? { code } : {}),
      },
      message,
      reason: body,
    })
  }

  if (providerHint === "anthropic" && extracted.type === "overloaded_error") {
    return new AIError({
      details: {
        kind: "provider",
        status: response.status,
        ...(code !== undefined ? { code } : {}),
        ...(retryAfterMs !== undefined ? { retryAfterMs } : {}),
      },
      message,
      isRetryable: true,
      reason: body,
    })
  }

  if (providerHint === "google") {
    const gStatus = typeof extracted.status === "string" ? extracted.status.toUpperCase() : ""
    if (gStatus === "UNAUTHENTICATED" || gStatus === "PERMISSION_DENIED") {
      return new AIError({
        details: { kind: "auth", status: response.status, ...(code !== undefined ? { code } : {}) },
        message,
        reason: body,
      })
    }
    if (gStatus === "RESOURCE_EXHAUSTED") {
      const kind = isQuotaExceededText(message, code) ? "quota-exceeded" : "rate-limit"
      return new AIError({
        details: {
          kind,
          status: response.status,
          ...(code !== undefined ? { code } : {}),
          ...(retryAfterMs !== undefined ? { retryAfterMs } : {}),
        },
        message,
        reason: body,
      })
    }
    if (gStatus === "INVALID_ARGUMENT") {
      const kind = isContextOverflowText(message, code) ? "context-overflow" : "invalid-request"
      return new AIError({
        details: {
          kind,
          status: response.status,
          ...(code !== undefined ? { code } : {}),
          ...(extracted.param !== undefined ? { parameter: extracted.param } : {}),
        },
        message,
        reason: body,
      })
    }
  }

  if (isContextOverflowText(message, code) && (response.status === 400 || response.status === 422 || response.status === 413)) {
    return new AIError({
      details: {
        kind: "context-overflow",
        status: response.status,
        ...(code !== undefined ? { code } : {}),
      },
      message,
      reason: body,
    })
  }

  return normalizeHttpError({
    status: response.status,
    message,
    ...(code !== undefined ? { code } : {}),
    ...(extracted.param !== undefined ? { parameter: extracted.param } : {}),
    retryAfterHeader,
    body,
  })
}

export const normalizeMidStreamError = (
  payload: unknown,
  fallbackMessage = "Provider stream error",
): AIError => {
  const extracted = extractProviderError(payload)
  const message = extracted.message ?? fallbackMessage
  const code = extracted.code ?? (typeof extracted.status === "string" ? extracted.status : undefined)
  const lowerType = (extracted.type ?? "").toLowerCase()
  const lowerCode = (code ?? "").toLowerCase()
  const lowerMsg = message.toLowerCase()

  let details: AIErrorDetails
  if (isAnthropicInvalidSignature(message)) {
    details = { kind: "invalid-reasoning", ...(code !== undefined ? { code } : {}) }
  } else if (isContextOverflowText(message, code)) {
    details = { kind: "context-overflow", ...(code !== undefined ? { code } : {}) }
  } else if (isQuotaExceededText(message, code)) {
    details = { kind: "quota-exceeded", ...(code !== undefined ? { code } : {}) }
  } else if (lowerType.includes("rate_limit") || lowerCode.includes("rate_limit") || lowerMsg.includes("rate limit")) {
    details = { kind: "rate-limit", ...(code !== undefined ? { code } : {}) }
  } else if (lowerType.includes("authentication") || lowerCode.includes("auth") || lowerCode.includes("invalid_api_key")) {
    details = { kind: "auth", ...(code !== undefined ? { code } : {}) }
  } else if (lowerCode.includes("content_filter") || lowerCode.includes("content_policy") || lowerCode.includes("safety")) {
    details = { kind: "content-filter", ...(code !== undefined ? { code } : {}) }
  } else if (lowerType === "invalid_request_error" || lowerCode === "invalid_request" || extracted.param !== undefined) {
    details = {
      kind: "invalid-request",
      ...(code !== undefined ? { code } : {}),
      ...(extracted.param !== undefined ? { parameter: extracted.param } : {}),
    }
  } else {
    details = { kind: "provider", ...(code !== undefined ? { code } : {}) }
  }

  return new AIError({
    details,
    message,
    reason: payload,
  })
}
