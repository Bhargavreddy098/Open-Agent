import {
  WEB_LIMITS,
  WebCapabilityError,
  truncateText,
  type WebCrawlPage,
  type WebCrawlRequest,
  type WebCrawlResponse,
  type WebExtractionFormat,
  type WebFetchContentFormat,
  type WebFetchDocumentMetadata,
  type WebFetchLink,
  type WebFetchRequest,
  type WebFetchResponse,
  type WebFetchTableOfContentsEntry,
  type WebSearchRequest,
  type WebSearchResponse,
  type WebSearchResult,
} from "../contracts.ts"

type JsonRecord = Record<string, unknown>

const isRecord = (value: unknown): value is JsonRecord =>
  typeof value === "object" && value !== null && !Array.isArray(value)

const safeTruncate = (value: string, maxCharacters: number): string =>
  truncateText(value, maxCharacters).text

const readTrimmedString = (value: unknown, maxLength: number): string | undefined => {
  if (typeof value !== "string") {
    return undefined
  }
  const trimmed = value.trim()
  if (trimmed.length === 0) {
    return undefined
  }
  return safeTruncate(trimmed, maxLength)
}

const readOptionalNumber = (value: unknown): number | undefined =>
  typeof value === "number" && Number.isFinite(value) ? value : undefined

const readNumberInRange = (value: unknown, minimum: number, maximum: number): number | undefined => {
  const numeric = readOptionalNumber(value)
  if (numeric === undefined || numeric < minimum || numeric > maximum) {
    return undefined
  }
  return numeric
}

const malformed = (): WebCapabilityError =>
  new WebCapabilityError(
    "malformed_response",
    "The web provider returned an unexpected response.",
  )

export const parseHoundToolPayload = (content: unknown): JsonRecord => {
  let parsed: unknown = content

  if (typeof content === "string") {
    try {
      parsed = JSON.parse(content)
    } catch {
      throw malformed()
    }
  }

  if (!isRecord(parsed)) {
    throw malformed()
  }

  return parsed
}

const parseSearchResultUrl = (raw: string): URL | null => {
  const trimmed = raw.trim()
  if (trimmed.length === 0 || trimmed.startsWith("/")) {
    return null
  }
  try {
    const parsed = new URL(trimmed)
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      return null
    }
    if (parsed.username !== "" || parsed.password !== "") {
      return null
    }
    return parsed
  } catch {
    return null
  }
}

export const classifyProviderError = (error: string): WebCapabilityError => {
  const lower = error.toLowerCase()
  if (lower.includes("rate limit") || lower.includes("429") || lower.includes("too many requests")) {
    return new WebCapabilityError(
      "rate_limited",
      "The web provider is rate limiting requests. Try again later.",
    )
  }
  if (lower.includes("timeout") || lower.includes("timed out")) {
    return new WebCapabilityError("timeout", "The web request timed out.")
  }
  if (lower.includes("browser") && (lower.includes("unavailable") || lower.includes("not importable"))) {
    return new WebCapabilityError(
      "capability_unavailable",
      "Browser rendering is not installed for the web capability.",
    )
  }
  if (lower.includes("pdfplumber") || lower.includes("ocr")) {
    return new WebCapabilityError(
      "capability_unavailable",
      "PDF or OCR support is not installed for the web capability.",
    )
  }
  if (
    lower.includes("internal/private") ||
    lower.includes("url is not allowed") ||
    lower.includes("not allowed") && lower.includes("url") ||
    lower.includes("unsupported url scheme") ||
    lower.includes("private network") ||
    lower.includes("security")
  ) {
    return new WebCapabilityError("blocked", "The URL is not allowed by the web security policy.")
  }
  return new WebCapabilityError(
    "upstream_failure",
    "The web provider could not complete the request.",
  )
}

const readStringArray = (value: unknown): ReadonlyArray<string> => {
  if (!Array.isArray(value)) {
    return []
  }
  const entries: Array<string> = []
  for (const entry of value) {
    if (typeof entry === "string" && entry.trim().length > 0) {
      entries.push(entry.trim())
    }
  }
  return entries
}

export const normalizeHoundSearchResponse = (
  payload: JsonRecord,
  request: WebSearchRequest,
): WebSearchResponse => {
  const rawResults = payload.results
  if (!Array.isArray(rawResults)) {
    throw malformed()
  }

  const engineBlocked = readStringArray(payload.engine_blocked)
  const enginesUsed = Array.isArray(payload.engine_blocked) || Array.isArray(payload.engines_used)
    ? readStringArray(payload.engines_used)
    : null
  const error = typeof payload.error === "string" ? payload.error.trim() : ""

  if (error.length > 0 && rawResults.length === 0) {
    throw classifyProviderError(error)
  }

  const results: WebSearchResult[] = []
  let droppedResults = 0

  for (const entry of rawResults) {
    if (!isRecord(entry)) {
      droppedResults += 1
      continue
    }
    if (typeof entry.title !== "string" || typeof entry.url !== "string" || typeof entry.snippet !== "string") {
      throw malformed()
    }

    const parsedUrl = parseSearchResultUrl(entry.url)
    if (parsedUrl === null) {
      droppedResults += 1
      continue
    }

    const domain =
      typeof entry.domain === "string" && entry.domain.trim().length > 0
        ? entry.domain.trim().toLowerCase()
        : parsedUrl.hostname.toLowerCase()
    const source = readTrimmedString(entry.source, 120)
    const sourceType = readTrimmedString(entry.source_type, 40)
    const consensus = readTrimmedString(entry.engines_consensus, 40)
    const fetchHint = readTrimmedString(entry.fetch_relevance, 16)
    const relevance = readNumberInRange(entry.relevance_score, 0, 1)

    results.push({
      title: safeTruncate(entry.title.trim(), WEB_LIMITS.titleMaxLength),
      url: parsedUrl.href,
      snippet: safeTruncate(entry.snippet.trim(), WEB_LIMITS.snippetMaxLength),
      domain,
      ...(source !== undefined ? { source } : {}),
      ...(sourceType !== undefined ? { sourceType } : {}),
      ...(consensus !== undefined ? { consensus } : {}),
      ...(relevance !== undefined ? { relevance } : {}),
      ...(fetchHint !== undefined ? { fetchHint } : {}),
    })
  }

  if (results.length === 0 && droppedResults > 0) {
    throw new WebCapabilityError(
      "malformed_response",
      "The web search provider returned no usable results.",
    )
  }

  const partial =
    engineBlocked.length > 0 ||
    droppedResults > 0 ||
    error.length > 0 ||
    (enginesUsed !== null && enginesUsed.length === 0)

  const relatedQueries = readStringArray(payload.related_queries)
    .map((query) => safeTruncate(query, WEB_LIMITS.relatedQueryMaxLength))
    .slice(0, WEB_LIMITS.relatedQueriesMax)
  const ranking = readTrimmedString(payload.rerank_mode, 32)

  return {
    query: request.query,
    results: results.slice(0, request.limit),
    partial,
    ...(relatedQueries.length > 0 ? { relatedQueries } : {}),
    ...(ranking !== undefined && ranking !== "merge" ? { ranking } : {}),
  }
}

const normalizeFetchUrl = (raw: unknown, fallback: string): string => {
  if (typeof raw === "string" && raw.trim().length > 0) {
    try {
      const parsed = new URL(raw.trim())
      if (
        (parsed.protocol === "http:" || parsed.protocol === "https:") &&
        parsed.username === "" &&
        parsed.password === ""
      ) {
        return parsed.href
      }
    } catch {
      return fallback
    }
  }
  return fallback
}

export const classifyHoundFetchFailure = (payload: JsonRecord): WebCapabilityError => {
  const error = typeof payload.error === "string" ? payload.error.trim() : ""
  const lower = error.toLowerCase()
  const status = typeof payload.status === "number" ? payload.status : 0

  if (
    lower.includes("internal/private") ||
    lower.includes("proxy connect failed") ||
    lower.includes("403 forbidden") ||
    lower.includes("url is not allowed") ||
    lower.includes("blocked") ||
    lower.includes("robots") ||
    lower.includes("not allowed by")
  ) {
    return new WebCapabilityError(
      "blocked",
      "The URL is not allowed by the web security policy.",
    )
  }
  if (lower.includes("browser_unavailable") || lower.includes("browser unavailable") || lower.includes("browser deps")) {
    return new WebCapabilityError(
      "capability_unavailable",
      "Browser rendering is not installed for the web capability.",
    )
  }
  if (lower.includes("timeout") || lower.includes("timed out")) {
    return new WebCapabilityError("timeout", "The web fetch request timed out.")
  }
  if (lower.includes("rate limit") || lower.includes("429")) {
    return new WebCapabilityError(
      "rate_limited",
      "The website is rate limiting requests. Try again later.",
    )
  }
  if (
    lower.includes("js_shell") ||
    lower.includes("javascript") ||
    lower.includes("auth_wall") ||
    lower.includes("paywall") ||
    lower.includes("captcha")
  ) {
    return new WebCapabilityError(
      "unsupported_content",
      "The page did not provide readable text through an HTTP-only fetch.",
    )
  }
  if (lower.includes("pdfplumber") || lower.includes("pdf extraction requires")) {
    return new WebCapabilityError(
      "capability_unavailable",
      "PDF reading is not installed for the web capability.",
    )
  }
  if (lower.includes("password") && lower.includes("pdf")) {
    return new WebCapabilityError(
      "unsupported_content",
      "Encrypted documents are not supported.",
    )
  }
  if (status === 0 && error.includes("error sending request")) {
    return new WebCapabilityError(
      "upstream_failure",
      "The web page could not be reached.",
    )
  }
  return new WebCapabilityError(
    "upstream_failure",
    "The web page could not be retrieved.",
  )
}

const readContentParts = (raw: unknown): string => {
  if (Array.isArray(raw)) {
    const parts: Array<string> = []
    for (const part of raw) {
      if (typeof part !== "string") {
        throw malformed()
      }
      if (part.length > 0) {
        parts.push(part)
      }
    }
    return parts.join("\n\n")
  }
  if (typeof raw === "string") {
    return raw
  }
  throw malformed()
}

const readContentFormat = (extractedType: unknown): WebFetchContentFormat => {
  const lowered = typeof extractedType === "string" ? extractedType.toLowerCase() : ""
  switch (lowered) {
    case "text":
    case "txt":
      return "text"
    case "article":
      return "article"
    case "structured":
      return "structured"
    default:
      return "markdown"
  }
}

const readDocumentMetadata = (raw: unknown): WebFetchDocumentMetadata | undefined => {
  if (!isRecord(raw)) {
    return undefined
  }
  const publishedAt = readTrimmedString(raw.published_time, 64)
  const author = readTrimmedString(raw.author, 160)
  const description = readTrimmedString(raw.description, 500)
  const siteName = readTrimmedString(raw.site_name, 160)
  if (
    publishedAt === undefined &&
    author === undefined &&
    description === undefined &&
    siteName === undefined
  ) {
    return undefined
  }
  return {
    ...(publishedAt !== undefined ? { publishedAt } : {}),
    ...(author !== undefined ? { author } : {}),
    ...(description !== undefined ? { description } : {}),
    ...(siteName !== undefined ? { siteName } : {}),
  }
}

const readTableOfContents = (raw: unknown): ReadonlyArray<WebFetchTableOfContentsEntry> => {
  if (!Array.isArray(raw)) {
    return []
  }
  const entries: Array<WebFetchTableOfContentsEntry> = []
  for (const entry of raw.slice(0, 200)) {
    if (!isRecord(entry)) {
      continue
    }
    const title = readTrimmedString(entry.title, WEB_LIMITS.titleMaxLength)
    if (title === undefined) {
      continue
    }
    const level = readNumberInRange(entry.level, 1, 6) ?? 1
    const page = readNumberInRange(entry.page, 1, 100_000)
    const endPage = readNumberInRange(entry.end_page, 1, 100_000)
    entries.push({
      level,
      title,
      ...(page !== undefined ? { page } : {}),
      ...(endPage !== undefined ? { endPage } : {}),
    })
  }
  return entries
}

const readLinkGroup = (raw: unknown): ReadonlyArray<WebFetchLink> => {
  if (!Array.isArray(raw)) {
    return []
  }
  const links: Array<WebFetchLink> = []
  for (const entry of raw) {
    if (!isRecord(entry)) {
      continue
    }
    if (typeof entry.url !== "string") {
      continue
    }
    const parsed = parseSearchResultUrl(entry.url)
    if (parsed === null) {
      continue
    }
    const text = readTrimmedString(entry.text, 200)
    links.push({ url: parsed.href, ...(text !== undefined ? { text } : {}) })
  }
  return links
}

const readLinks = (
  raw: unknown,
): { readonly links: ReadonlyArray<WebFetchLink>; readonly primarySource?: string } => {
  if (!isRecord(raw)) {
    return { links: [] }
  }
  const citations = readLinkGroup(raw.citations)
  const navigation = readLinkGroup(raw.navigation)
  const external = readLinkGroup(raw.external)
  const seen = new Set<string>()
  const links: Array<WebFetchLink> = []
  for (const link of [...citations, ...navigation, ...external]) {
    if (links.length >= WEB_LIMITS.linksMax) {
      break
    }
    if (seen.has(link.url)) {
      continue
    }
    seen.add(link.url)
    links.push(link)
  }
  const primaryRaw = typeof raw.primary_source === "string" ? parseSearchResultUrl(raw.primary_source) : null
  return {
    links,
    ...(primaryRaw !== null ? { primarySource: primaryRaw.href } : {}),
  }
}

export const normalizeHoundFetchResponse = (
  payload: JsonRecord,
  request: WebFetchRequest,
  fallbackUrl: string,
): WebFetchResponse => {
  const status = typeof payload.status === "number" ? payload.status : 0
  const error = typeof payload.error === "string" ? payload.error.trim() : ""
  const contentOk =
    typeof payload.content_ok === "boolean" ? payload.content_ok : status >= 200 && status < 400

  if (!contentOk || error.length > 0 || status === 0 || status >= 400) {
    if (error.length === 0 && status >= 400) {
      throw new WebCapabilityError("upstream_failure", "The web page could not be retrieved.")
    }
    throw classifyHoundFetchFailure(payload)
  }

  const rawContent = readContentParts(payload.content)
  if (rawContent.trim().length === 0) {
    throw new WebCapabilityError(
      "unsupported_content",
      "The page did not contain readable text.",
    )
  }

  const truncation = truncateText(rawContent, request.maxCharacters)
  const rawTotal =
    typeof payload.total_extracted_chars === "number" &&
    Number.isSafeInteger(payload.total_extracted_chars) &&
    payload.total_extracted_chars >= 0
      ? payload.total_extracted_chars
      : truncation.totalCharacters
  const totalCharacters = Math.max(rawTotal, truncation.totalCharacters)

  const metadata = isRecord(payload.metadata) ? payload.metadata : null
  const title = metadata !== null ? readTrimmedString(metadata.title, WEB_LIMITS.titleMaxLength) : undefined
  const documentMetadata = metadata !== null ? readDocumentMetadata(metadata) : undefined
  const tableOfContents = readTableOfContents(payload.table_of_contents)
  const pageType = readTrimmedString(payload.page_type, 32)
  const sourceType = readTrimmedString(payload.source_type, 32)
  const fetcher = readTrimmedString(payload.fetcher_used, 32)
  const qualityScore = readNumberInRange(payload.quality_score, 0, 1)
  const archivedAt = readTrimmedString(payload.archived_at, 64)
  const nextOffsetRaw = readNumberInRange(payload.next_offset, 1, WEB_LIMITS.offsetMax)
  const truncated = payload.is_truncated === true || truncation.truncated
  const { links, primarySource } = request.includeLinks === true ? readLinks(payload.links) : { links: [], primarySource: undefined }

  return {
    url: normalizeFetchUrl(payload.url, fallbackUrl),
    ...(title !== undefined ? { title } : {}),
    content: truncation.text,
    contentFormat: readContentFormat(payload.extracted_type),
    truncated,
    returnedCharacters: Array.from(truncation.text).length,
    totalCharacters,
    ...(truncated && nextOffsetRaw !== undefined ? { nextOffset: nextOffsetRaw } : {}),
    ...(fetcher !== undefined ? { fetcher } : {}),
    ...(pageType !== undefined ? { pageType } : {}),
    ...(sourceType !== undefined ? { sourceType } : {}),
    ...(typeof payload.is_official === "boolean" ? { official: payload.is_official } : {}),
    ...(payload.is_stale === true ? { stale: true } : {}),
    ...(payload.cached === true ? { cached: true } : {}),
    ...(archivedAt !== undefined ? { archivedAt } : {}),
    ...(qualityScore !== undefined && qualityScore > 0 ? { qualityScore } : {}),
    ...(documentMetadata !== undefined ? { metadata: documentMetadata } : {}),
    ...(tableOfContents.length > 0 ? { tableOfContents } : {}),
    ...(links.length > 0 ? { links } : {}),
    ...(primarySource !== undefined ? { primarySource } : {}),
  }
}

export const normalizeHoundBulkResponse = (
  payload: JsonRecord,
  request: WebFetchRequest,
  urls: ReadonlyArray<string>,
): {
  readonly results: ReadonlyArray<WebFetchResponse>
  readonly total: number
  readonly successful: number
  readonly failures?: ReadonlyArray<{ readonly url: string; readonly error: string }>
} => {
  const rawResults = payload.results
  if (!Array.isArray(rawResults)) {
    throw malformed()
  }

  const results: Array<WebFetchResponse> = []
  const failures: Array<{ readonly url: string; readonly error: string }> = []
  let successful = 0

  for (const [index, entry] of rawResults.entries()) {
    if (!isRecord(entry)) {
      throw malformed()
    }
    const fallbackUrl = urls[index] ?? String(entry.url ?? "")
    try {
      const normalized = normalizeHoundFetchResponse(entry, request, fallbackUrl)
      results.push(normalized)
      successful += 1
    } catch (error) {
      if (!(error instanceof WebCapabilityError)) {
        throw error
      }
      failures.push({ url: fallbackUrl, error: error.message })
    }
  }

  return {
    results,
    total: rawResults.length,
    successful,
    ...(failures.length > 0 ? { failures } : {}),
  }
}

const readCrawlPage = (entry: JsonRecord, discoveredOnly: boolean): WebCrawlPage | null => {
  if (typeof entry.url !== "string") {
    return null
  }
  const parsedUrl = parseSearchResultUrl(entry.url)
  if (parsedUrl === null) {
    return null
  }
  const content = entry.content === undefined ? "" : readContentParts(entry.content)
  const truncated = entry.is_truncated === true
  const nextOffset = readNumberInRange(entry.next_offset, 1, WEB_LIMITS.offsetMax)
  const title = readTrimmedString(entry.title, WEB_LIMITS.titleMaxLength)
  const pageType = readTrimmedString(entry.page_type, 32)
  const lastmod = readTrimmedString(entry.lastmod, 64)
  const error = readTrimmedString(entry.error, 300)
  const contentCharacters = readNumberInRange(entry.content_chars, 0, WEB_LIMITS.crawlTotalCharactersMax) ?? Array.from(content).length
  return {
    url: parsedUrl.href,
    depth: readNumberInRange(entry.depth, 0, WEB_LIMITS.crawlDepthMax) ?? 0,
    status: readNumberInRange(entry.status, -1, 599) ?? 0,
    contentOk: entry.content_ok === true,
    ...(title !== undefined ? { title } : {}),
    ...(pageType !== undefined ? { pageType } : {}),
    content: discoveredOnly ? "" : content,
    truncated,
    ...(truncated && nextOffset !== undefined ? { nextOffset } : {}),
    contentCharacters,
    ...(lastmod !== undefined ? { lastmod } : {}),
    ...(error !== undefined && entry.content_ok !== true ? { error } : {}),
  }
}

export const normalizeHoundCrawlResponse = (
  payload: JsonRecord,
  request: WebCrawlRequest,
): WebCrawlResponse => {
  const rawPages = payload.pages
  if (!Array.isArray(rawPages)) {
    throw malformed()
  }

  const crawlError = typeof payload.error === "string" ? payload.error.trim() : ""
  const discoverOnly = payload.discover_only === true

  if (crawlError.length > 0 && rawPages.length === 0) {
    throw classifyProviderError(crawlError)
  }

  const pages: Array<WebCrawlPage> = []
  for (const entry of rawPages) {
    if (!isRecord(entry)) {
      continue
    }
    const page = readCrawlPage(entry, discoverOnly)
    if (page !== null) {
      pages.push(page)
    }
  }

  return {
    startUrl: normalizeFetchUrl(payload.start_url, request.url),
    pages: pages.slice(0, request.maxPages),
    pagesCrawled: readNumberInRange(payload.pages_crawled, 0, 10_000) ?? pages.length,
    pagesDiscovered: readNumberInRange(payload.pages_discovered, 0, 1_000_000) ?? pages.length,
    discoverOnly,
    sitemapUsed: payload.sitemap_used === true,
    truncated: {
      byBudget: payload.truncated_by_budget === true,
      byMaxPages: payload.truncated_by_max_pages === true,
      byTime: payload.truncated_by_time === true,
    },
  }
}

export const HOUND_EXTRACTION_FORMATS: ReadonlyArray<WebExtractionFormat> = [
  "markdown",
  "text",
  "article",
  "structured",
]
