export {
  WEB_CAPABILITY_PROFILES,
  WEB_DISABLED_CAPABILITIES,
  WEB_EXTRACTION_FORMATS,
  WEB_FRESHNESS_VALUES,
  WEB_LIMITS,
  WEB_PATTERNS,
  WEB_RENDER_MODES,
  WEB_SECURITY_POLICY,
  WEB_SITEMAP_MODES,
  WEB_TOOL_NAMES,
  WebCapabilityError,
  resolveWebCapabilityEnablement,
  truncateText,
  type WebCacheAdminProvider,
  type WebCacheClearRequest,
  type WebCacheClearResponse,
  type WebCapabilityConfiguration,
  type WebCapabilityEnablement,
  type WebCapabilityProfile,
  type WebScreenshotProvider,
  type WebScreenshotRequest,
  type WebScreenshotResponse,
  type WebVersionInfo,
  type WebCrawlPage,
  type WebCrawlProvider,
  type WebCrawlRequest,
  type WebCrawlResponse,
  type WebErrorCode,
  type WebExecutionContext,
  type WebExtractionFormat,
  type WebFetchBulkResponse,
  type WebFetchContentFormat,
  type WebFetchDocumentMetadata,
  type WebFetchLink,
  type WebFetchProvider,
  type WebFetchRequest,
  type WebFetchResponse,
  type WebFetchTableOfContentsEntry,
  type WebFreshness,
  type WebRenderMode,
  type WebSearchProvider,
  type WebSearchRequest,
  type WebSearchResponse,
  type WebSearchResult,
  type WebSitemapMode,
  type WebToolName,
} from "./contracts.ts"

export {
  webCrawlInputSchema,
  webFetchInputSchema,
  webSearchInputSchema,
} from "./schemas.ts"

export {
  parseWebCrawlInput,
  parseWebFetchInput,
  parseWebSearchInput,
  type ParsedWebToolInput,
} from "./validation.ts"

export {
  createAbortError,
  createWebRequestLimiter,
  type WebRequestLimiter,
} from "./limiter.ts"

export { createWebTools, type WebToolOptions } from "./tools.ts"

export {
  EMPTY_WEB_CAPABILITY_STATUS,
  HOUND_ENGINE_VERSION,
  HOUND_PROFILES_ENV,
  buildWebCapabilityStatus,
  detectHoundProxyPatch,
  resolveHoundProfiles,
  type BuildWebCapabilityStatusInput,
  type WebCapabilityStatus,
} from "./capabilities.ts"

export {
  parseHoundGatewayUrl,
  parseHoundLoopbackUrl,
  resolveHoundEnvConfig,
  type HoundEnvConfig,
} from "./hound/config.ts"

export {
  classifyHoundFetchFailure,
  classifyProviderError,
  normalizeHoundBulkResponse,
  normalizeHoundCrawlResponse,
  normalizeHoundFetchResponse,
  normalizeHoundSearchResponse,
  parseHoundToolPayload,
} from "./hound/normalize.ts"

export {
  HOUND_BROWSER_TIMEOUT_MS,
  HOUND_CRAWL_CONCURRENCY,
  HOUND_CRAWL_TIMEOUT_MS,
  HOUND_MAX_CONCURRENT_REQUESTS,
  HOUND_MAX_RESPONSE_BYTES,
  HOUND_SEARCH_TIMEOUT_MS,
  createHoundBifrostProvider,
  type HoundBifrostAdapterOptions,
  type HoundBifrostProvider,
} from "./hound/adapter.ts"

export {
  HOUND_PROXY_CONFIG_RELATIVE_PATH,
  writeHoundProxyConfig,
  type WriteHoundProxyConfigInput,
} from "./hound/proxy-config.ts"

export {
  registerHoundMcp,
  type RegisteredHoundMcp,
  type RegisterHoundMcpInput,
} from "./hound/registration.ts"

export {
  handleWebAdminRoutes,
  checkHoundVersion,
  type VersionCheckInput,
  type WebAdminDependencies,
} from "./admin.ts"
