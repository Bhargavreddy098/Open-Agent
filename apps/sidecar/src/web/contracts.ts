export const WEB_TOOL_NAMES = {
  webSearch: "web_search",
  webFetch: "web_fetch",
  webCrawl: "web_crawl",
} as const

/**
 * Capabilities that stay unavailable in this release. Screenshot capture moved
 * out of this list once the provisioner started patching Hound's auto stealthy
 * session to use OpenAgent's egress proxy (see scripts/provision-hound.ts).
 */
export const WEB_DISABLED_CAPABILITIES: ReadonlyArray<string> = []

export const WEB_CAPABILITY_PROFILES = {
  core: "core",
  browser: "browser",
  documents: "documents",
  intelligence: "intelligence",
} as const

export type WebCapabilityProfile =
  (typeof WEB_CAPABILITY_PROFILES)[keyof typeof WEB_CAPABILITY_PROFILES]

export const WEB_LIMITS = {
  queryMaxLength: 400,
  searchResultsDefault: 5,
  searchResultsMax: 10,
  searchPageMax: 10,
  languageMaxLength: 16,
  regionMaxLength: 32,
  locationMaxLength: 40,
  siteMaxLength: 253,
  excludeSitesMax: 5,
  relatedQueriesMax: 5,
  relatedQueryMaxLength: 200,
  urlMaxLength: 2048,
  bulkUrlsMax: 4,
  cssSelectorMaxLength: 512,
  focusMaxLength: 200,
  offsetMax: 1_000_000,
  pdfPagesMaxLength: 64,
  fetchCharactersMin: 500,
  fetchCharactersDefault: 20_000,
  fetchCharactersMax: 50_000,
  crawlPagesMax: 10,
  crawlDepthMax: 2,
  crawlPathFilterMax: 6,
  crawlPathEntryMaxLength: 200,
  crawlTotalCharactersMin: 2_000,
  crawlTotalCharactersDefault: 20_000,
  crawlTotalCharactersMax: 60_000,
  crawlPerPageCharsDefault: 6_000,
  titleMaxLength: 300,
  snippetMaxLength: 500,
  linksMax: 40,
} as const

export const WEB_PATTERNS = {
  language: /^[A-Za-z]{2,3}(?:-[A-Za-z0-9]{2,8})?$/,
  region: /^[A-Za-z]{2}(?:-[A-Za-z0-9]{2,8})?$/,
  location: /^[A-Za-z0-9][A-Za-z0-9 ,._-]{0,39}$/,
  site: /^[A-Za-z0-9](?:[A-Za-z0-9.-]{0,251}[A-Za-z0-9])?$/,
  pathPrefix: /^\/[A-Za-z0-9\-._~!$&'()*+,;=:@%/{}\[\]]{0,199}$/,
  cssSelector: /^[A-Za-z0-9*#._>\s:[\]()=,"'+~-]{1,512}$/,
  pdfPages: /^\d{1,4}(?:-\d{1,4})?(?:,\d{1,4}(?:-\d{1,4})?)*$/,
} as const

export const WEB_FRESHNESS_VALUES = ["day", "week", "month", "year"] as const

export type WebFreshness = (typeof WEB_FRESHNESS_VALUES)[number]

export const WEB_EXTRACTION_FORMATS = ["markdown", "text", "article", "structured"] as const

export type WebExtractionFormat = (typeof WEB_EXTRACTION_FORMATS)[number]

export const WEB_RENDER_MODES = ["http", "browser"] as const

export type WebRenderMode = (typeof WEB_RENDER_MODES)[number]

export const WEB_SITEMAP_MODES = ["off", "auto", "only"] as const

export type WebSitemapMode = (typeof WEB_SITEMAP_MODES)[number]

export const WEB_SECURITY_POLICY = {
  webFetchRequiresEgressGuard: true,
  proxyOverridesAllowed: false,
  resultExtractionEnabled: false,
  browserNavigationRequiresEgressGuard: true,
  screenshotRequiresEgressGuard: true,
  pdfPasswordSupported: false,
  localFileAccessThroughProvider: false,
} as const

export type WebToolName =
  (typeof WEB_TOOL_NAMES)[keyof typeof WEB_TOOL_NAMES]

export type WebErrorCode =
  | "invalid_input"
  | "blocked"
  | "provider_unavailable"
  | "rate_limited"
  | "timeout"
  | "malformed_response"
  | "oversized_content"
  | "unsupported_content"
  | "upstream_failure"
  | "capability_unavailable"

export class WebCapabilityError extends Error {
  readonly code: WebErrorCode

  constructor(code: WebErrorCode, message: string) {
    super(message)
    this.name = "WebCapabilityError"
    this.code = code
  }
}

export interface WebSearchRequest {
  readonly query: string
  readonly limit: number
  readonly page: number
  readonly language?: string
  readonly region?: string
  readonly location?: string
  readonly site?: string
  readonly excludeSites?: ReadonlyArray<string>
  readonly freshness?: WebFreshness
}

export interface WebSearchResult {
  readonly title: string
  readonly url: string
  readonly snippet: string
  readonly domain?: string
  readonly source?: string
  readonly sourceType?: string
  readonly consensus?: string
  readonly relevance?: number
  readonly fetchHint?: string
}

export interface WebSearchResponse {
  readonly query: string
  readonly results: ReadonlyArray<WebSearchResult>
  readonly partial: boolean
  readonly relatedQueries?: ReadonlyArray<string>
  readonly ranking?: string
}

export interface WebSearchProvider {
  readonly search: (
    request: WebSearchRequest,
    context: WebExecutionContext,
  ) => Promise<WebSearchResponse>
}

export interface WebFetchRequest {
  readonly url?: string
  readonly urls?: ReadonlyArray<string>
  readonly maxCharacters: number
  readonly format?: WebExtractionFormat
  readonly cssSelector?: string
  readonly focus?: string
  readonly offset?: number
  readonly render?: WebRenderMode
  readonly includeLinks?: boolean
  readonly pdfPages?: string
}

export type WebFetchContentFormat = "markdown" | "text" | "article" | "structured"

export interface WebFetchLink {
  readonly url: string
  readonly text?: string
}

export interface WebFetchDocumentMetadata {
  readonly publishedAt?: string
  readonly author?: string
  readonly description?: string
  readonly siteName?: string
}

export interface WebFetchTableOfContentsEntry {
  readonly level: number
  readonly title: string
  readonly page?: number
  readonly endPage?: number
}

export interface WebFetchResponse {
  readonly url: string
  readonly title?: string
  readonly content: string
  readonly contentFormat: WebFetchContentFormat
  readonly truncated: boolean
  readonly returnedCharacters: number
  readonly totalCharacters: number
  readonly nextOffset?: number
  readonly fetcher?: string
  readonly pageType?: string
  readonly sourceType?: string
  readonly official?: boolean
  readonly stale?: boolean
  readonly cached?: boolean
  readonly archivedAt?: string
  readonly qualityScore?: number
  readonly metadata?: WebFetchDocumentMetadata
  readonly tableOfContents?: ReadonlyArray<WebFetchTableOfContentsEntry>
  readonly links?: ReadonlyArray<WebFetchLink>
  readonly primarySource?: string
}

export interface WebFetchBulkResponse {
  readonly results: ReadonlyArray<WebFetchResponse>
  readonly total: number
  readonly successful: number
  readonly failures?: ReadonlyArray<{ readonly url: string; readonly error: string }>
}

export interface WebFetchProvider {
  readonly fetch: (
    request: WebFetchRequest,
    context: WebExecutionContext,
  ) => Promise<WebFetchResponse | WebFetchBulkResponse>
}

export interface WebCrawlRequest {
  readonly url: string
  readonly focus?: string
  readonly maxPages: number
  readonly maxDepth: number
  readonly pathInclude?: ReadonlyArray<string>
  readonly pathExclude?: ReadonlyArray<string>
  readonly discoverOnly?: boolean
  readonly sitemap?: WebSitemapMode
  readonly maxTotalCharacters: number
}

export interface WebCrawlPage {
  readonly url: string
  readonly depth: number
  readonly status: number
  readonly contentOk: boolean
  readonly title?: string
  readonly pageType?: string
  readonly content: string
  readonly truncated: boolean
  readonly nextOffset?: number
  readonly contentCharacters: number
  readonly lastmod?: string
  readonly error?: string
}

export interface WebCrawlResponse {
  readonly startUrl: string
  readonly pages: ReadonlyArray<WebCrawlPage>
  readonly pagesCrawled: number
  readonly pagesDiscovered: number
  readonly discoverOnly: boolean
  readonly sitemapUsed: boolean
  readonly truncated: {
    readonly byBudget: boolean
    readonly byMaxPages: boolean
    readonly byTime: boolean
  }
}

export interface WebCrawlProvider {
  readonly crawl: (
    request: WebCrawlRequest,
    context: WebExecutionContext,
  ) => Promise<WebCrawlResponse>
}

export interface WebExecutionContext {
  readonly signal: AbortSignal
  readonly callId: string
}
export interface WebScreenshotRequest {
  readonly url: string
  readonly fullPage?: boolean
  readonly imageType?: "png" | "jpeg"
  readonly quality?: number
  readonly waitMs?: number
}

export interface WebScreenshotResponse {
  readonly url: string
  readonly mediaType: string
  readonly base64: string
  readonly bytes: number
}

export interface WebScreenshotProvider {
  readonly screenshot: (
    request: WebScreenshotRequest,
    context: WebExecutionContext,
  ) => Promise<WebScreenshotResponse>
}

export interface WebCacheClearRequest {
  readonly all: boolean
}

export interface WebCacheClearResponse {
  readonly message: string
  readonly purged: number
}

export interface WebCacheAdminProvider {
  readonly clearCache: (
    request: WebCacheClearRequest,
    context: WebExecutionContext,
  ) => Promise<WebCacheClearResponse>
}

export interface WebVersionInfo {
  readonly installed: string
  readonly latest: string
  readonly upToDate: boolean
  readonly updateCommand: string
}

export interface WebCapabilityConfiguration {
  readonly providerConfigured: boolean
  readonly egressGuardConfigured: boolean
  readonly profiles?: ReadonlyArray<WebCapabilityProfile>
  /** Whether the installed Hound runtime carries the proxied auto-session patch. */
  readonly screenshotPatchApplied?: boolean
}

export interface WebCapabilityEnablement {
  readonly webSearch: boolean
  readonly webFetch: boolean
  readonly webCrawl: boolean
  readonly browserRendering: boolean
  readonly screenshot: boolean
  readonly pdfExtraction: boolean
  readonly ocr: boolean
  readonly neuralRanking: boolean
}

const ALL_PROFILES: ReadonlyArray<WebCapabilityProfile> = ["core", "browser", "documents", "intelligence"]

export const resolveWebCapabilityEnablement = (
  configuration: WebCapabilityConfiguration,
): WebCapabilityEnablement => {
  const profiles = configuration.profiles ?? ALL_PROFILES
  const installed = new Set(profiles)
  const guarded = configuration.providerConfigured && configuration.egressGuardConfigured
  return {
    webSearch: configuration.providerConfigured,
    webFetch: guarded,
    webCrawl: guarded && installed.has("core"),
    // Hound's stealthy fetcher accepts OpenAgent's proxy per request, so browser
    // rendering stays on the egress-guarded path.
    browserRendering: guarded && installed.has("browser"),
    // Screenshot uses Hound's auto stealthy session. It only reaches the guard
    // once the provisioner's source patch routes that session through the
    // configured proxy; without the patch it would connect directly.
    screenshot:
      guarded && installed.has("browser") && configuration.screenshotPatchApplied === true,
    // PDF text extraction needs pdfplumber; OCR additionally needs the local
    // rapidocr models. Both are installed by the documents profile.
    pdfExtraction: guarded && installed.has("documents"),
    ocr: guarded && installed.has("documents"),
    neuralRanking: configuration.providerConfigured && installed.has("intelligence"),
  }
}

export const truncateText = (
  value: string,
  maxCharacters: number,
): { readonly text: string; readonly truncated: boolean; readonly totalCharacters: number } => {
  const characters = Array.from(value)
  if (characters.length <= maxCharacters) {
    return {
      text: value,
      truncated: false,
      totalCharacters: characters.length,
    }
  }

  return {
    text: characters.slice(0, maxCharacters).join(""),
    truncated: true,
    totalCharacters: characters.length,
  }
}
