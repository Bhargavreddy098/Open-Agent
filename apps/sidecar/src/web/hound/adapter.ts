import type { Secret } from "@openagent/ai"
import {
  BifrostMcpError,
  type BifrostManagementClient,
} from "../../gateway/bifrost/index.ts"
import {
  WEB_LIMITS,
  WebCapabilityError,
  type WebCacheAdminProvider,
  type WebCacheClearRequest,
  type WebCacheClearResponse,
  type WebCrawlProvider,
  type WebCrawlRequest,
  type WebCrawlResponse,
  type WebExecutionContext,
  type WebFetchBulkResponse,
  type WebFetchProvider,
  type WebFetchRequest,
  type WebFetchResponse,
  type WebScreenshotProvider,
  type WebScreenshotRequest,
  type WebScreenshotResponse,
  type WebSearchProvider,
  type WebSearchRequest,
  type WebSearchResponse,
} from "../contracts.ts"
import { createAbortError, createWebRequestLimiter } from "../limiter.ts"
import {
  normalizeHoundBulkResponse,
  normalizeHoundCrawlResponse,
  normalizeHoundFetchResponse,
  normalizeHoundSearchResponse,
  parseHoundToolPayload,
} from "./normalize.ts"

export interface HoundBifrostAdapterOptions {
  readonly management: BifrostManagementClient
  readonly virtualKey: Secret
  readonly searchToolName: string
  readonly fetchToolName: string
  readonly crawlToolName?: string
  readonly screenshotToolName?: string
  readonly cacheClearToolName?: string
  readonly egressProxyUrl: string
  readonly searchTimeoutMs?: number
  readonly fetchTimeoutMs?: number
  readonly browserTimeoutMs?: number
  readonly crawlTimeoutMs?: number
  readonly screenshotTimeoutMs?: number
  readonly maxResponseBytes?: number
  readonly maxConcurrentRequests?: number
}

export interface HoundBifrostProvider
  extends WebSearchProvider,
    WebFetchProvider,
    WebCrawlProvider,
    WebScreenshotProvider,
    WebCacheAdminProvider {}

export const HOUND_SEARCH_TIMEOUT_MS = 25_000
export const HOUND_FETCH_TIMEOUT_MS = 30_000
export const HOUND_BROWSER_TIMEOUT_MS = 45_000
export const HOUND_CRAWL_TIMEOUT_MS = 50_000
export const HOUND_MAX_RESPONSE_BYTES = 2_000_000
export const HOUND_MAX_CONCURRENT_REQUESTS = 2
// Crawl runs its own bounded fan-out; one crawl at a time keeps memory flat.
export const HOUND_CRAWL_CONCURRENCY = 1
export const HOUND_SCREENSHOT_TIMEOUT_MS = 45_000
export const HOUND_SCREENSHOT_MAX_RESPONSE_BYTES = 8_000_000
const HOUND_SCREENSHOT_TOOL_TIMEOUT_MS = 35_000
const HOUND_CACHE_CLEAR_TIMEOUT_MS = 10_000
const HOUND_FETCH_TOOL_TIMEOUT_MS = 25_000
const HOUND_BROWSER_TOOL_TIMEOUT_MS = 40_000
const HOUND_CRAWL_DEADLINE_MS = 45_000
const HOUND_CRAWL_PAGE_TIMEOUT_MS = 15_000
const HOUND_SEARCH_INTERNAL_RESULTS_MAX = 30
// Bounded background cache: repeated research over the same pages stays local.
const HOUND_FETCH_CACHE_TTL_SECONDS = 300
const HOUND_CRAWL_CACHE_TTL_SECONDS = 300

const houndSitemapOption = (mode: WebCrawlRequest["sitemap"]): true | "auto" | false => {
  if (mode === "only") {
    return true
  }
  if (mode === "auto") {
    return "auto"
  }
  return false
}

const mapBifrostError = (error: unknown, signal: AbortSignal): never => {
  if (signal.aborted) {
    throw createAbortError(signal.reason)
  }
  if (!(error instanceof BifrostMcpError)) {
    throw new WebCapabilityError(
      "provider_unavailable",
      "The web provider is unavailable.",
    )
  }
  switch (error.code) {
    case "aborted":
      throw createAbortError(signal.reason)
    case "timeout":
      throw new WebCapabilityError("timeout", "The web request timed out.")
    case "oversized":
      throw new WebCapabilityError(
        "oversized_content",
        "The web page response was too large to return safely.",
      )
    case "malformed":
      throw new WebCapabilityError(
        "malformed_response",
        "The web provider returned an unreadable response.",
      )
    case "unavailable":
      throw new WebCapabilityError(
        "provider_unavailable",
        "The web provider is unavailable.",
      )
    case "http_error": {
      const status = error.httpStatus ?? 0
      if (status === 403) {
        throw new WebCapabilityError(
          "blocked",
          "The web tool is not permitted by the gateway policy.",
        )
      }
      if (status === 429) {
        throw new WebCapabilityError(
          "rate_limited",
          "The web provider is rate limiting requests. Try again later.",
        )
      }
      if (status === 408 || status === 504) {
        throw new WebCapabilityError("timeout", "The web request timed out.")
      }
      if (status === 401 || status === 404) {
        throw new WebCapabilityError(
          "provider_unavailable",
          "The web provider is unavailable.",
        )
      }
      throw new WebCapabilityError(
        "upstream_failure",
        "The web provider could not complete the request.",
      )
    }
  }
}

export const createHoundBifrostProvider = (
  options: HoundBifrostAdapterOptions,
): HoundBifrostProvider => {
  const limiter = createWebRequestLimiter(
    options.maxConcurrentRequests ?? HOUND_MAX_CONCURRENT_REQUESTS,
  )
  const crawlLimiter = createWebRequestLimiter(HOUND_CRAWL_CONCURRENCY)
  const searchTimeoutMs = options.searchTimeoutMs ?? HOUND_SEARCH_TIMEOUT_MS
  const fetchTimeoutMs = options.fetchTimeoutMs ?? HOUND_FETCH_TIMEOUT_MS
  const browserTimeoutMs = options.browserTimeoutMs ?? HOUND_BROWSER_TIMEOUT_MS
  const crawlTimeoutMs = options.crawlTimeoutMs ?? HOUND_CRAWL_TIMEOUT_MS
  const screenshotTimeoutMs = options.screenshotTimeoutMs ?? HOUND_SCREENSHOT_TIMEOUT_MS
  const maxResponseBytes = options.maxResponseBytes ?? HOUND_MAX_RESPONSE_BYTES

  if (options.egressProxyUrl.trim().length === 0) {
    throw new Error("Hound web tools require a configured egress guard proxy")
  }

  const executeContent = async (
    toolName: string,
    argumentsRecord: Record<string, unknown>,
    timeoutMs: number,
    context: WebExecutionContext,
    responseByteLimit: number = maxResponseBytes,
  ): Promise<unknown> => {
    try {
      const result = await options.management.executeMcpTool(
        {
          id: context.callId,
          name: toolName,
          argumentsJson: JSON.stringify(argumentsRecord),
        },
        {
          virtualKey: options.virtualKey,
          signal: context.signal,
          timeoutMs,
          maxResponseBytes: responseByteLimit,
        },
      )
      return result.content
    } catch (error) {
      if (error instanceof WebCapabilityError) {
        if (context.signal.aborted) {
          throw createAbortError(context.signal.reason)
        }
        throw error
      }
      return mapBifrostError(error, context.signal)
    }
  }

  const execute = async (
    toolName: string,
    argumentsRecord: Record<string, unknown>,
    timeoutMs: number,
    context: WebExecutionContext,
  ): Promise<Record<string, unknown>> => {
    const content = await executeContent(toolName, argumentsRecord, timeoutMs, context)
    return parseHoundToolPayload(content)
  }

  // Every Hound network path OpenAgent enables goes through the egress guard:
  // the HTTP fetcher receives the proxy per request and the browser tier only
  // runs with that same proxy on its browser context.
  const guardedOptions = (overrides: Record<string, unknown>): Record<string, unknown> => ({
    proxy: options.egressProxyUrl,
    // Hound's robots.txt fetch ignores the configured proxy, so robots checks
    // stay off to keep every outbound connection on the egress-guarded path.
    respect_robots: false,
    main_content_only: true,
    use_trafilatura: true,
    include_media: false,
    ...overrides,
  })

  const fetchOne = async (
    request: WebFetchRequest,
    context: WebExecutionContext,
  ): Promise<WebFetchResponse> => {
    const renderBrowser = request.render === "browser"
    const argumentsRecord: Record<string, unknown> = {
      url: request.url,
      extraction_type: request.format ?? "markdown",
      max_content_chars: request.maxCharacters,
      timeout: renderBrowser ? HOUND_BROWSER_TOOL_TIMEOUT_MS : HOUND_FETCH_TOOL_TIMEOUT_MS,
      force_fetcher: renderBrowser ? "stealthy" : "http",
      cache_ttl: renderBrowser ? 0 : HOUND_FETCH_CACHE_TTL_SECONDS,
      options: guardedOptions({
        include_links: request.includeLinks === true,
      }),
    }
    if (request.offset !== undefined) {
      argumentsRecord.offset = request.offset
    }
    if (request.cssSelector !== undefined) {
      argumentsRecord.css_selector = request.cssSelector
    }
    if (request.focus !== undefined) {
      argumentsRecord.focus = request.focus
    }
    if (request.pdfPages !== undefined) {
      argumentsRecord.pages = request.pdfPages
    }
    const payload = await execute(
      options.fetchToolName,
      argumentsRecord,
      renderBrowser ? browserTimeoutMs : fetchTimeoutMs,
      context,
    )
    return normalizeHoundFetchResponse(payload, request, request.url ?? "")
  }

  const fetchBulk = async (
    request: WebFetchRequest,
    urls: ReadonlyArray<string>,
    context: WebExecutionContext,
  ): Promise<WebFetchBulkResponse> => {
    const renderBrowser = request.render === "browser"
    const payload = await execute(
      options.fetchToolName,
      {
        urls,
        extraction_type: request.format ?? "markdown",
        max_content_chars: request.maxCharacters,
        timeout: renderBrowser ? HOUND_BROWSER_TOOL_TIMEOUT_MS : HOUND_FETCH_TOOL_TIMEOUT_MS,
        force_fetcher: renderBrowser ? "stealthy" : "http",
        cache_ttl: renderBrowser ? 0 : HOUND_FETCH_CACHE_TTL_SECONDS,
        options: guardedOptions({}),
      },
      Math.max(browserTimeoutMs, fetchTimeoutMs),
      context,
    )
    return normalizeHoundBulkResponse(payload, request, urls)
  }

  return {
    search: async (
      request: WebSearchRequest,
      context: WebExecutionContext,
    ): Promise<WebSearchResponse> => {
      const internalResults = Math.min(
        Math.max(request.limit * 3, 12),
        HOUND_SEARCH_INTERNAL_RESULTS_MAX,
      )
      const searchOptions: Record<string, unknown> = {
        max_results: internalResults,
        cache_ttl: 300,
        page: request.page,
      }
      if (request.language !== undefined) {
        searchOptions.language = request.language
      }
      if (request.region !== undefined) {
        searchOptions.region = request.region
      }
      if (request.location !== undefined) {
        searchOptions.location = request.location
      }
      if (request.site !== undefined) {
        searchOptions.site = request.site
      }
      if (request.excludeSites !== undefined && request.excludeSites.length > 0) {
        searchOptions.exclude_sites = request.excludeSites
      }
      if (request.freshness !== undefined) {
        searchOptions.freshness = request.freshness
      }

      const payload = await limiter.run(context.signal, () =>
        execute(
          options.searchToolName,
          {
            query: request.query,
            options: searchOptions,
          },
          searchTimeoutMs,
          context,
        ),
      )
      return normalizeHoundSearchResponse(payload, request)
    },

    fetch: async (
      request: WebFetchRequest,
      context: WebExecutionContext,
    ): Promise<WebFetchResponse | WebFetchBulkResponse> => {
      if (request.urls !== undefined) {
        return limiter.run(context.signal, () => fetchBulk(request, request.urls ?? [], context))
      }
      return limiter.run(context.signal, () => fetchOne(request, context))
    },

    crawl: async (
      request: WebCrawlRequest,
      context: WebExecutionContext,
    ): Promise<WebCrawlResponse> => {
      if (options.crawlToolName === undefined) {
        throw new WebCapabilityError(
          "capability_unavailable",
          "Website crawling is not enabled for this installation.",
        )
      }
      const crawlOptions: Record<string, unknown> = {
        max_pages: Math.min(request.maxPages, WEB_LIMITS.crawlPagesMax),
        max_depth: Math.min(request.maxDepth, WEB_LIMITS.crawlDepthMax),
        max_content_chars_per: WEB_LIMITS.crawlPerPageCharsDefault,
        max_total_chars: request.maxTotalCharacters,
        concurrency: 2,
        cache_ttl: HOUND_CRAWL_CACHE_TTL_SECONDS,
        respect_robots: false,
        force_fetcher: "http",
        timeout: HOUND_CRAWL_PAGE_TIMEOUT_MS,
        deadline_ms: HOUND_CRAWL_DEADLINE_MS,
        sitemap: houndSitemapOption(request.sitemap),
      }
      if (request.pathInclude !== undefined) {
        crawlOptions.path_include = request.pathInclude
      }
      if (request.pathExclude !== undefined) {
        crawlOptions.path_exclude = request.pathExclude
      }
      const payload = await crawlLimiter.run(context.signal, () =>
        execute(
          options.crawlToolName ?? "",
          {
            url: request.url,
            discover_only: request.discoverOnly === true,
            ...(request.focus !== undefined ? { focus: request.focus } : {}),
            options: crawlOptions,
          },
          crawlTimeoutMs,
          context,
        ),
      )
      return normalizeHoundCrawlResponse(payload, request)
    },
    screenshot: async (
      request: WebScreenshotRequest,
      context: WebExecutionContext,
    ): Promise<WebScreenshotResponse> => {
      if (options.screenshotToolName === undefined) {
        throw new WebCapabilityError(
          "capability_unavailable",
          "Screenshot capture is not enabled for this installation.",
        )
      }
      const screenshotOptions: Record<string, unknown> = {
        full_page: request.fullPage === true,
        image_type: request.imageType ?? "png",
        timeout: HOUND_SCREENSHOT_TOOL_TIMEOUT_MS,
      }
      if (request.quality !== undefined) {
        screenshotOptions.quality = request.quality
      }
      if (request.waitMs !== undefined) {
        screenshotOptions.wait = request.waitMs
      }
      const content = await executeContent(
        options.screenshotToolName,
        { url: request.url, options: screenshotOptions },
        screenshotTimeoutMs,
        context,
        Math.max(maxResponseBytes, HOUND_SCREENSHOT_MAX_RESPONSE_BYTES),
      )
      return normalizeHoundScreenshot(content, request.url)
    },
    clearCache: async (
      request: WebCacheClearRequest,
      context: WebExecutionContext,
    ): Promise<WebCacheClearResponse> => {
      if (options.cacheClearToolName === undefined) {
        throw new WebCapabilityError(
          "capability_unavailable",
          "Web cache administration is not enabled for this installation.",
        )
      }
      const payload = await execute(
        options.cacheClearToolName,
        { all: request.all },
        HOUND_CACHE_CLEAR_TIMEOUT_MS,
        context,
      )
      if (typeof payload.message !== "string" || typeof payload.purged !== "number") {
        throw new WebCapabilityError(
          "malformed_response",
          "The web provider returned an unreadable cache response.",
        )
      }
      return { message: payload.message, purged: Math.max(0, Math.trunc(payload.purged)) }
    },
  }
}

const decodeScreenshotBlocks = (
  content: unknown,
): { readonly base64: string; readonly mediaType: string; readonly pageUrl: string } => {
  const malformed = (): never => {
    throw new WebCapabilityError(
      "malformed_response",
      "The web provider returned an unreadable screenshot.",
    )
  }
  let parsed: unknown = content
  if (typeof content === "string") {
    try {
      parsed = JSON.parse(content)
    } catch {
      return malformed()
    }
  }
  let blocks: ReadonlyArray<unknown> = [parsed]
  if (Array.isArray(parsed)) {
    blocks = parsed
  } else if (parsed !== null && typeof parsed === "object" && "content" in parsed && Array.isArray(parsed.content)) {
    blocks = parsed.content
  }
  let base64 = ""
  let mediaType = ""
  let pageUrl = ""
  for (const block of blocks) {
    if (block === null || typeof block !== "object") {
      continue
    }
    const record = block as Record<string, unknown>
    if (record.type === "image" && typeof record.data === "string" && record.data.length > 0) {
      base64 = record.data
      mediaType = typeof record.mimeType === "string" ? record.mimeType : "image/png"
    }
    if (record.type === "text" && typeof record.text === "string") {
      const text = record.text.trim()
      if (text.startsWith("http://") || text.startsWith("https://")) {
        pageUrl = text
      }
    }
  }
  if (base64.length === 0 || !/^[A-Za-z0-9+/=\r\n]+$/.test(base64)) {
    return malformed()
  }
  return { base64, mediaType, pageUrl }
}

const normalizeHoundScreenshot = (
  content: unknown,
  requestedUrl: string,
): WebScreenshotResponse => {
  const decoded = decodeScreenshotBlocks(content)
  const bytes = Buffer.byteLength(decoded.base64.replace(/[\r\n]/g, ""), "base64")
  return {
    url: decoded.pageUrl.length > 0 ? decoded.pageUrl : requestedUrl,
    mediaType: decoded.mediaType,
    base64: decoded.base64,
    bytes: Math.max(0, bytes),
  }
}
