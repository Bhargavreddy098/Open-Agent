import { readJsonObject, sendError, sendJson } from "../http/respond.ts"
import { HOUND_ENGINE_VERSION } from "./capabilities.ts"
import {
  WebCapabilityError,
  type WebCacheAdminProvider,
  type WebErrorCode,
  type WebScreenshotProvider,
  type WebScreenshotRequest,
  type WebVersionInfo,
} from "./contracts.ts"
import { HOUND_SCREENSHOT_MAX_RESPONSE_BYTES, HOUND_SCREENSHOT_TIMEOUT_MS } from "./hound/adapter.ts"

/**
 * Administrative web routes. These are not model tools: the Settings page calls
 * them directly with the sidecar session token. Screenshot and cache clear run
 * through Hound's MCP tools via Bifrost; the version check runs in the sidecar
 * through the egress guard so no outbound call skips the guard.
 */

const PYPI_HOUND_URL = "https://pypi.org/pypi/hound-mcp/json"
const VERSION_CHECK_TIMEOUT_MS = 10_000
const VERSION_RESPONSE_MAX_BYTES = 200_000
const VERSION_PATTERN = /^\d{1,4}\.\d{1,4}\.\d{1,4}$/

const ERROR_STATUS: Readonly<Record<WebErrorCode, number>> = {
  invalid_input: 400,
  blocked: 403,
  provider_unavailable: 503,
  rate_limited: 429,
  timeout: 504,
  malformed_response: 502,
  oversized_content: 413,
  unsupported_content: 422,
  upstream_failure: 502,
  capability_unavailable: 409,
}

const sendWebError = (
  error: unknown,
  contexts: string,
  corsHeaders: Record<string, string>,
): Response => {
  if (error instanceof WebCapabilityError) {
    const status = ERROR_STATUS[error.code]
    const code = error.code === "invalid_input" ? "INVALID_REQUEST" : "WEB_PROVIDER_ERROR"
    return sendError(status, code, error.message, corsHeaders)
  }
  const message = error instanceof Error ? error.message : "The web request failed"
  if (message.toLowerCase().includes("abort")) {
    return sendError(499, "CANCELLED", `${contexts} was cancelled`, corsHeaders)
  }
  return sendError(500, "INTERNAL_ERROR", `${contexts} failed`, corsHeaders)
}

const rejectUnknownKeys = (
  body: Record<string, unknown>,
  allowed: ReadonlyArray<string>,
): string | null => {
  const unknown = Object.keys(body).find((key) => !allowed.includes(key))
  return unknown === undefined ? null : `Unknown field: ${unknown}`
}

const parseScreenshotRequest = (
  body: Record<string, unknown>,
): { readonly ok: true; readonly value: WebScreenshotRequest } | { readonly ok: false; readonly message: string } => {
  const unknown = rejectUnknownKeys(body, ["url", "fullPage", "imageType", "quality", "waitMs"])
  if (unknown !== null) {
    return { ok: false, message: unknown }
  }
  if (typeof body.url !== "string" || body.url.trim().length === 0) {
    return { ok: false, message: "url must be a non-empty string" }
  }
  const url = body.url.trim()
  if (url.length > 2048) {
    return { ok: false, message: "url is too long" }
  }
  let parsed: URL
  try {
    parsed = new URL(url)
  } catch {
    return { ok: false, message: "url must be an absolute URL" }
  }
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
    return { ok: false, message: "url must use http or https" }
  }
  const imageType = body.imageType ?? "png"
  if (imageType !== "png" && imageType !== "jpeg") {
    return { ok: false, message: "imageType must be png or jpeg" }
  }
  const request: {
    url: string
    fullPage?: boolean
    imageType: "png" | "jpeg"
    quality?: number
    waitMs?: number
  } = { url, imageType }
  if (body.fullPage !== undefined) {
    if (typeof body.fullPage !== "boolean") {
      return { ok: false, message: "fullPage must be a boolean" }
    }
    request.fullPage = body.fullPage
  }
  if (body.quality !== undefined) {
    if (
      typeof body.quality !== "number" ||
      !Number.isInteger(body.quality) ||
      body.quality < 1 ||
      body.quality > 100
    ) {
      return { ok: false, message: "quality must be an integer from 1 to 100" }
    }
    if (imageType !== "jpeg") {
      return { ok: false, message: "quality is only valid with imageType jpeg" }
    }
    request.quality = body.quality
  }
  if (body.waitMs !== undefined) {
    if (
      typeof body.waitMs !== "number" ||
      !Number.isInteger(body.waitMs) ||
      body.waitMs < 0 ||
      body.waitMs > 10_000
    ) {
      return { ok: false, message: "waitMs must be an integer from 0 to 10000" }
    }
    request.waitMs = body.waitMs
  }
  return { ok: true, value: request }
}

const compareVersions = (left: string, right: string): number => {
  const leftParts = left.split(".").map(Number)
  const rightParts = right.split(".").map(Number)
  for (let index = 0; index < 3; index += 1) {
    const difference = (leftParts[index] ?? 0) - (rightParts[index] ?? 0)
    if (difference !== 0) {
      return difference
    }
  }
  return 0
}

export interface VersionCheckInput {
  readonly egressProxyUrl: string
  readonly signal: AbortSignal
}

/** Checks the latest hound-mcp release on PyPI through the egress guard. */
export const checkHoundVersion = async (input: VersionCheckInput): Promise<WebVersionInfo> => {
  const controller = new AbortController()
  const timer = setTimeout(() => controller.abort(), VERSION_CHECK_TIMEOUT_MS)
  const onAbort = (): void => controller.abort(input.signal.reason)
  input.signal.addEventListener("abort", onAbort, { once: true })
  try {
    let response: Response
    try {
      response = await fetch(PYPI_HOUND_URL, {
        headers: { Accept: "application/json" },
        redirect: "error",
        signal: controller.signal,
        proxy: input.egressProxyUrl,
      } as RequestInit & { proxy: string })
    } catch {
      if (input.signal.aborted) {
        throw new WebCapabilityError("provider_unavailable", "The update check was cancelled.")
      }
      throw new WebCapabilityError(
        "provider_unavailable",
        "Could not reach PyPI through the egress guard to check the Hound version.",
      )
    }
    if (!response.ok) {
      throw new WebCapabilityError(
        "provider_unavailable",
        `PyPI answered with HTTP ${response.status}.`,
      )
    }
    const text = await response.text()
    if (text.length > VERSION_RESPONSE_MAX_BYTES) {
      throw new WebCapabilityError(
        "oversized_content",
        "The PyPI version response was too large to read safely.",
      )
    }
    let parsed: unknown
    try {
      parsed = JSON.parse(text)
    } catch {
      throw new WebCapabilityError("malformed_response", "PyPI returned an unreadable response.")
    }
    const info =
      parsed !== null && typeof parsed === "object"
        ? (parsed as { info?: unknown }).info
        : undefined
    const latest =
      info !== null && typeof info === "object"
        ? (info as { version?: unknown }).version
        : undefined
    if (typeof latest !== "string" || !VERSION_PATTERN.test(latest)) {
      throw new WebCapabilityError("malformed_response", "PyPI did not report a usable version.")
    }
    return {
      installed: HOUND_ENGINE_VERSION,
      latest,
      upToDate: compareVersions(HOUND_ENGINE_VERSION, latest) >= 0,
      updateCommand: "bun run provision:hound -- --force",
    }
  } finally {
    clearTimeout(timer)
    input.signal.removeEventListener("abort", onAbort)
  }
}

export interface WebAdminDependencies {
  readonly screenshotProvider?: WebScreenshotProvider
  readonly screenshotEnabled: boolean
  readonly cacheProvider?: WebCacheAdminProvider
  readonly egressProxyUrl?: string
  readonly checkVersion?: (input: VersionCheckInput) => Promise<WebVersionInfo>
}

export const handleWebAdminRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: WebAdminDependencies,
): Promise<Response | null> => {
  if (
    url.pathname !== "/v1/web/screenshot" &&
    url.pathname !== "/v1/web/cache/clear" &&
    url.pathname !== "/v1/web/version"
  ) {
    return null
  }

  if (url.pathname === "/v1/web/version") {
    if (request.method !== "GET") {
      return sendError(405, "METHOD_NOT_ALLOWED", "Use GET to check the Hound version", corsHeaders)
    }
    const egressProxyUrl = deps.egressProxyUrl
    if (egressProxyUrl === undefined) {
      return sendError(409, "CAPABILITY_UNAVAILABLE", "The egress guard is not running", corsHeaders)
    }
    try {
      const check = deps.checkVersion ?? checkHoundVersion
      return sendJson(
        200,
        await check({ egressProxyUrl, signal: request.signal }),
        corsHeaders,
      )
    } catch (error: unknown) {
      return sendWebError(error, "The version check", corsHeaders)
    }
  }

  if (request.method !== "POST") {
    return sendError(405, "METHOD_NOT_ALLOWED", "Use POST for this web admin route", corsHeaders)
  }

  try {
    const body = await readJsonObject(request)
    if (body === null) {
      return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", corsHeaders)
    }

    if (url.pathname === "/v1/web/screenshot") {
      if (!deps.screenshotEnabled || deps.screenshotProvider === undefined) {
        return sendError(
          409,
          "CAPABILITY_UNAVAILABLE",
          "Screenshot capture needs the browser profile and the patched Hound runtime.",
          corsHeaders,
        )
      }
      const parsed = parseScreenshotRequest(body)
      if (!parsed.ok) {
        return sendError(400, "INVALID_REQUEST", parsed.message, corsHeaders)
      }
      const screenshot = await deps.screenshotProvider.screenshot(parsed.value, {
        signal: request.signal,
        callId: `screenshot-${crypto.randomUUID()}`,
      })
      if (screenshot.base64.length > HOUND_SCREENSHOT_MAX_RESPONSE_BYTES) {
        return sendError(413, "OVERSIZED_CONTENT", "The screenshot was too large to return", corsHeaders)
      }
      return sendJson(
        200,
        {
          url: screenshot.url,
          mediaType: screenshot.mediaType,
          bytes: screenshot.bytes,
          timeoutMs: HOUND_SCREENSHOT_TIMEOUT_MS,
          base64: screenshot.base64,
        },
        corsHeaders,
      )
    }

    const unknown = rejectUnknownKeys(body, ["all"])
    if (unknown !== null) {
      return sendError(400, "INVALID_REQUEST", unknown, corsHeaders)
    }
    if (body.all !== undefined && typeof body.all !== "boolean") {
      return sendError(400, "INVALID_REQUEST", "all must be a boolean", corsHeaders)
    }
    if (deps.cacheProvider === undefined) {
      return sendError(409, "CAPABILITY_UNAVAILABLE", "The web cache is not available", corsHeaders)
    }
    const cleared = await deps.cacheProvider.clearCache(
      { all: body.all === true },
      { signal: request.signal, callId: `cache-clear-${crypto.randomUUID()}` },
    )
    return sendJson(200, cleared, corsHeaders)
  } catch (error: unknown) {
    return sendWebError(error, "The web admin request", corsHeaders)
  }
}
