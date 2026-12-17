import {
  WEB_EXTRACTION_FORMATS,
  WEB_FRESHNESS_VALUES,
  WEB_LIMITS,
  WEB_PATTERNS,
  WEB_RENDER_MODES,
  WEB_SITEMAP_MODES,
  type WebCrawlRequest,
  type WebExtractionFormat,
  type WebFetchRequest,
  type WebFreshness,
  type WebRenderMode,
  type WebSearchRequest,
  type WebSitemapMode,
} from "./contracts.ts"

export type ParsedWebToolInput<T> =
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly message: string }

type ParsedValue<T> = ParsedWebToolInput<T>

const invalid = <T>(message: string): ParsedValue<T> => ({
  ok: false,
  message,
})

const asRecord = (input: unknown, label: string): ParsedValue<Record<string, unknown>> => {
  if (typeof input !== "object" || input === null || Array.isArray(input)) {
    return invalid(`${label} input must be an object`)
  }
  return { ok: true, value: input as Record<string, unknown> }
}

const rejectUnknownKeys = <T>(
  record: Record<string, unknown>,
  label: string,
  allowed: ReadonlyArray<string>,
): ParsedValue<T> | null => {
  const allowedKeys = new Set(allowed)
  for (const key of Object.keys(record)) {
    if (!allowedKeys.has(key)) {
      return invalid(`Unknown ${label} field: ${key}`)
    }
  }
  return null
}

const parseOptionalHint = (
  raw: unknown,
  field: string,
  maxLength: number,
  pattern: RegExp,
): ParsedValue<string | undefined> => {
  if (raw === undefined || raw === null) {
    return { ok: true, value: undefined }
  }
  if (typeof raw !== "string") {
    return invalid(`${field} must be a string`)
  }
  const trimmed = raw.trim()
  if (trimmed.length === 0) {
    return invalid(`${field} must not be empty`)
  }
  if (trimmed.length > maxLength || !pattern.test(trimmed)) {
    return invalid(`${field} is not valid`)
  }
  return { ok: true, value: trimmed }
}

const parseOptionalEnum = <T extends string>(
  raw: unknown,
  field: string,
  values: ReadonlyArray<T>,
): ParsedValue<T | undefined> => {
  if (raw === undefined || raw === null) {
    return { ok: true, value: undefined }
  }
  if (typeof raw !== "string" || !values.includes(raw as T)) {
    return invalid(`${field} must be one of: ${values.join(", ")}`)
  }
  return { ok: true, value: raw as T }
}

const parseOptionalBoolean = (
  raw: unknown,
  field: string,
): ParsedValue<boolean | undefined> => {
  if (raw === undefined || raw === null) {
    return { ok: true, value: undefined }
  }
  if (typeof raw !== "boolean") {
    return invalid(`${field} must be a boolean`)
  }
  return { ok: true, value: raw }
}

const parseOptionalInteger = (
  raw: unknown,
  field: string,
  minimum: number,
  maximum: number,
): ParsedValue<number | undefined> => {
  if (raw === undefined || raw === null) {
    return { ok: true, value: undefined }
  }
  if (typeof raw !== "number" || !Number.isSafeInteger(raw) || raw < minimum || raw > maximum) {
    return invalid(`${field} must be an integer between ${minimum} and ${maximum}`)
  }
  return { ok: true, value: raw }
}

const parseOptionalSiteList = (
  raw: unknown,
  field: string,
  maxItems: number,
): ParsedValue<ReadonlyArray<string> | undefined> => {
  if (raw === undefined || raw === null) {
    return { ok: true, value: undefined }
  }
  if (!Array.isArray(raw) || raw.length === 0 || raw.length > maxItems) {
    return invalid(`${field} must be a list of 1-${maxItems} domains`)
  }
  const domains: Array<string> = []
  for (const entry of raw) {
    if (typeof entry !== "string") {
      return invalid(`${field} entries must be strings`)
    }
    const trimmed = entry.trim()
    if (
      trimmed.length === 0 ||
      trimmed.length > WEB_LIMITS.siteMaxLength ||
      !WEB_PATTERNS.site.test(trimmed)
    ) {
      return invalid(`${field} entries must be valid domains`)
    }
    if (!domains.includes(trimmed)) {
      domains.push(trimmed)
    }
  }
  return { ok: true, value: domains }
}

const parseOptionalPathList = (
  raw: unknown,
  field: string,
  maxItems: number,
): ParsedValue<ReadonlyArray<string> | undefined> => {
  if (raw === undefined || raw === null) {
    return { ok: true, value: undefined }
  }
  if (!Array.isArray(raw) || raw.length === 0 || raw.length > maxItems) {
    return invalid(`${field} must be a list of 1-${maxItems} path prefixes`)
  }
  const paths: Array<string> = []
  for (const entry of raw) {
    if (typeof entry !== "string") {
      return invalid(`${field} entries must be strings`)
    }
    const trimmed = entry.trim()
    if (!WEB_PATTERNS.pathPrefix.test(trimmed)) {
      return invalid(`${field} entries must be absolute path prefixes such as "/docs"`)
    }
    if (!paths.includes(trimmed)) {
      paths.push(trimmed)
    }
  }
  return { ok: true, value: paths }
}

export const parseWebSearchInput = (input: unknown): ParsedValue<WebSearchRequest> => {
  const recordResult = asRecord(input, "Web search")
  if (!recordResult.ok) {
    return recordResult
  }
  const record = recordResult.value

  const unknownKey = rejectUnknownKeys<WebSearchRequest>(record, "web search", [
    "query",
    "limit",
    "page",
    "language",
    "region",
    "location",
    "site",
    "excludeSites",
    "freshness",
  ])
  if (unknownKey !== null) {
    return unknownKey
  }

  if (typeof record.query !== "string") {
    return invalid("query must be a string")
  }

  const query = record.query.trim()
  if (query.length === 0) {
    return invalid("query must not be empty")
  }
  if (query.length > WEB_LIMITS.queryMaxLength) {
    return invalid(`query must be at most ${WEB_LIMITS.queryMaxLength} characters`)
  }

  const limit = record.limit === undefined ? WEB_LIMITS.searchResultsDefault : record.limit
  if (
    typeof limit !== "number" ||
    !Number.isSafeInteger(limit) ||
    limit < 1 ||
    limit > WEB_LIMITS.searchResultsMax
  ) {
    return invalid(`limit must be an integer between 1 and ${WEB_LIMITS.searchResultsMax}`)
  }

  const page = record.page === undefined ? 0 : record.page
  if (
    typeof page !== "number" ||
    !Number.isSafeInteger(page) ||
    page < 0 ||
    page > WEB_LIMITS.searchPageMax
  ) {
    return invalid(`page must be an integer between 0 and ${WEB_LIMITS.searchPageMax}`)
  }

  const language = parseOptionalHint(
    record.language,
    "language",
    WEB_LIMITS.languageMaxLength,
    WEB_PATTERNS.language,
  )
  if (!language.ok) {
    return language
  }

  const region = parseOptionalHint(
    record.region,
    "region",
    WEB_LIMITS.regionMaxLength,
    WEB_PATTERNS.region,
  )
  if (!region.ok) {
    return region
  }

  const location = parseOptionalHint(
    record.location,
    "location",
    WEB_LIMITS.locationMaxLength,
    WEB_PATTERNS.location,
  )
  if (!location.ok) {
    return location
  }

  const site = parseOptionalHint(
    record.site,
    "site",
    WEB_LIMITS.siteMaxLength,
    WEB_PATTERNS.site,
  )
  if (!site.ok) {
    return site
  }

  const excludeSites = parseOptionalSiteList(
    record.excludeSites,
    "excludeSites",
    WEB_LIMITS.excludeSitesMax,
  )
  if (!excludeSites.ok) {
    return excludeSites
  }

  const freshness = parseOptionalEnum<WebFreshness>(
    record.freshness,
    "freshness",
    WEB_FRESHNESS_VALUES,
  )
  if (!freshness.ok) {
    return freshness
  }

  return {
    ok: true,
    value: {
      query,
      limit,
      page,
      ...(language.value !== undefined ? { language: language.value } : {}),
      ...(region.value !== undefined ? { region: region.value } : {}),
      ...(location.value !== undefined ? { location: location.value } : {}),
      ...(site.value !== undefined ? { site: site.value } : {}),
      ...(excludeSites.value !== undefined ? { excludeSites: excludeSites.value } : {}),
      ...(freshness.value !== undefined ? { freshness: freshness.value } : {}),
    },
  }
}

const parsePublicUrl = (raw: unknown, field: string): ParsedValue<string> => {
  if (typeof raw !== "string") {
    return invalid(`${field} must be a string`)
  }
  const trimmed = raw.trim()
  if (trimmed.length === 0) {
    return invalid(`${field} must not be empty`)
  }
  if (trimmed.length > WEB_LIMITS.urlMaxLength) {
    return invalid(`${field} must be at most ${WEB_LIMITS.urlMaxLength} characters`)
  }
  if (/\s/.test(trimmed)) {
    return invalid(`${field} must not contain whitespace`)
  }

  let parsed: URL
  try {
    parsed = new URL(trimmed)
  } catch {
    return invalid(`${field} must be a valid absolute URL`)
  }

  if (parsed.protocol !== "https:") {
    return invalid(`${field} must use the https scheme`)
  }
  if (parsed.username !== "" || parsed.password !== "") {
    return invalid(`${field} must not contain embedded credentials`)
  }
  if (parsed.hostname.length === 0) {
    return invalid(`${field} must include a hostname`)
  }
  return { ok: true, value: parsed.href }
}

const FETCH_FIELDS = [
  "url",
  "urls",
  "maxCharacters",
  "format",
  "cssSelector",
  "focus",
  "offset",
  "render",
  "includeLinks",
  "pdfPages",
] as const

export const parseWebFetchInput = (input: unknown): ParsedValue<WebFetchRequest> => {
  const recordResult = asRecord(input, "Web fetch")
  if (!recordResult.ok) {
    return recordResult
  }
  const record = recordResult.value

  const unknownKey = rejectUnknownKeys<WebFetchRequest>(record, "web fetch", FETCH_FIELDS)
  if (unknownKey !== null) {
    return unknownKey
  }

  const hasUrl = record.url !== undefined && record.url !== null
  const hasUrls = record.urls !== undefined && record.urls !== null
  if (hasUrl === hasUrls) {
    return invalid("Provide exactly one of url or urls")
  }

  let url: string | undefined
  let urls: ReadonlyArray<string> | undefined
  if (hasUrl) {
    const parsedUrl = parsePublicUrl(record.url, "url")
    if (!parsedUrl.ok) {
      return parsedUrl
    }
    url = parsedUrl.value
  } else {
    if (!Array.isArray(record.urls)) {
      return invalid("urls must be a list of public HTTPS URLs")
    }
    if (record.urls.length === 0 || record.urls.length > WEB_LIMITS.bulkUrlsMax) {
      return invalid(`urls must contain 1-${WEB_LIMITS.bulkUrlsMax} URLs`)
    }
    const collected: Array<string> = []
    for (const entry of record.urls) {
      const parsedUrl = parsePublicUrl(entry, "urls")
      if (!parsedUrl.ok) {
        return parsedUrl
      }
      if (!collected.includes(parsedUrl.value)) {
        collected.push(parsedUrl.value)
      }
    }
    urls = collected
  }

  const maxCharacters =
    record.maxCharacters === undefined
      ? WEB_LIMITS.fetchCharactersDefault
      : record.maxCharacters
  if (
    typeof maxCharacters !== "number" ||
    !Number.isSafeInteger(maxCharacters) ||
    maxCharacters < WEB_LIMITS.fetchCharactersMin ||
    maxCharacters > WEB_LIMITS.fetchCharactersMax
  ) {
    return invalid(
      `maxCharacters must be an integer between ${WEB_LIMITS.fetchCharactersMin} and ${WEB_LIMITS.fetchCharactersMax}`,
    )
  }

  const format = parseOptionalEnum<WebExtractionFormat>(
    record.format,
    "format",
    WEB_EXTRACTION_FORMATS,
  )
  if (!format.ok) {
    return format
  }

  const cssSelector = parseOptionalHint(
    record.cssSelector,
    "cssSelector",
    WEB_LIMITS.cssSelectorMaxLength,
    WEB_PATTERNS.cssSelector,
  )
  if (!cssSelector.ok) {
    return cssSelector
  }

  const focus = parseOptionalText(record.focus, "focus", WEB_LIMITS.focusMaxLength)
  if (!focus.ok) {
    return focus
  }

  const offset = parseOptionalInteger(record.offset, "offset", 0, WEB_LIMITS.offsetMax)
  if (!offset.ok) {
    return offset
  }

  const render = parseOptionalEnum<WebRenderMode>(record.render, "render", WEB_RENDER_MODES)
  if (!render.ok) {
    return render
  }

  const includeLinks = parseOptionalBoolean(record.includeLinks, "includeLinks")
  if (!includeLinks.ok) {
    return includeLinks
  }

  const pdfPages = parseOptionalHint(
    record.pdfPages,
    "pdfPages",
    WEB_LIMITS.pdfPagesMaxLength,
    WEB_PATTERNS.pdfPages,
  )
  if (!pdfPages.ok) {
    return pdfPages
  }

  if (urls !== undefined) {
    const bulkUnsupported = firstPresent([
      cssSelector.value !== undefined ? "cssSelector" : undefined,
      offset.value !== undefined ? "offset" : undefined,
      pdfPages.value !== undefined ? "pdfPages" : undefined,
      focus.value !== undefined ? "focus" : undefined,
    ])
    if (bulkUnsupported !== undefined) {
      return invalid(`${bulkUnsupported} is not supported with urls; fetch that URL separately`)
    }
  }

  return {
    ok: true,
    value: {
      ...(url !== undefined ? { url } : {}),
      ...(urls !== undefined ? { urls } : {}),
      maxCharacters,
      ...(format.value !== undefined ? { format: format.value } : {}),
      ...(cssSelector.value !== undefined ? { cssSelector: cssSelector.value } : {}),
      ...(focus.value !== undefined ? { focus: focus.value } : {}),
      ...(offset.value !== undefined ? { offset: offset.value } : {}),
      ...(render.value !== undefined ? { render: render.value } : {}),
      ...(includeLinks.value !== undefined ? { includeLinks: includeLinks.value } : {}),
      ...(pdfPages.value !== undefined ? { pdfPages: pdfPages.value } : {}),
    },
  }
}

const parseOptionalText = (
  raw: unknown,
  field: string,
  maxLength: number,
): ParsedValue<string | undefined> => {
  if (raw === undefined || raw === null) {
    return { ok: true, value: undefined }
  }
  if (typeof raw !== "string") {
    return invalid(`${field} must be a string`)
  }
  const trimmed = raw.trim()
  if (trimmed.length === 0) {
    return invalid(`${field} must not be empty`)
  }
  if (trimmed.length > maxLength || /[\u0000-\u001f\u007f]/.test(trimmed)) {
    return invalid(`${field} is not valid`)
  }
  return { ok: true, value: trimmed }
}

const firstPresent = (values: ReadonlyArray<string | undefined>): string | undefined =>
  values.find((value) => value !== undefined)

export const parseWebCrawlInput = (input: unknown): ParsedValue<WebCrawlRequest> => {
  const recordResult = asRecord(input, "Web crawl")
  if (!recordResult.ok) {
    return recordResult
  }
  const record = recordResult.value

  const unknownKey = rejectUnknownKeys<WebCrawlRequest>(record, "web crawl", [
    "url",
    "focus",
    "maxPages",
    "maxDepth",
    "pathInclude",
    "pathExclude",
    "discoverOnly",
    "sitemap",
    "maxTotalCharacters",
  ])
  if (unknownKey !== null) {
    return unknownKey
  }

  const parsedUrl = parsePublicUrl(record.url, "url")
  if (!parsedUrl.ok) {
    return parsedUrl
  }

  const focus = parseOptionalText(record.focus, "focus", WEB_LIMITS.focusMaxLength)
  if (!focus.ok) {
    return focus
  }

  const maxPages = parseOptionalInteger(record.maxPages, "maxPages", 1, WEB_LIMITS.crawlPagesMax)
  if (!maxPages.ok) {
    return maxPages
  }

  const maxDepth = parseOptionalInteger(record.maxDepth, "maxDepth", 0, WEB_LIMITS.crawlDepthMax)
  if (!maxDepth.ok) {
    return maxDepth
  }

  const pathInclude = parseOptionalPathList(
    record.pathInclude,
    "pathInclude",
    WEB_LIMITS.crawlPathFilterMax,
  )
  if (!pathInclude.ok) {
    return pathInclude
  }

  const pathExclude = parseOptionalPathList(
    record.pathExclude,
    "pathExclude",
    WEB_LIMITS.crawlPathFilterMax,
  )
  if (!pathExclude.ok) {
    return pathExclude
  }

  const discoverOnly = parseOptionalBoolean(record.discoverOnly, "discoverOnly")
  if (!discoverOnly.ok) {
    return discoverOnly
  }

  const sitemap = parseOptionalEnum<WebSitemapMode>(record.sitemap, "sitemap", WEB_SITEMAP_MODES)
  if (!sitemap.ok) {
    return sitemap
  }

  const maxTotalCharacters = parseOptionalInteger(
    record.maxTotalCharacters,
    "maxTotalCharacters",
    WEB_LIMITS.crawlTotalCharactersMin,
    WEB_LIMITS.crawlTotalCharactersMax,
  )
  if (!maxTotalCharacters.ok) {
    return maxTotalCharacters
  }

  return {
    ok: true,
    value: {
      url: parsedUrl.value,
      ...(focus.value !== undefined ? { focus: focus.value } : {}),
      maxPages: maxPages.value ?? 5,
      maxDepth: maxDepth.value ?? 1,
      ...(pathInclude.value !== undefined ? { pathInclude: pathInclude.value } : {}),
      ...(pathExclude.value !== undefined ? { pathExclude: pathExclude.value } : {}),
      ...(discoverOnly.value !== undefined ? { discoverOnly: discoverOnly.value } : {}),
      ...(sitemap.value !== undefined ? { sitemap: sitemap.value } : {}),
      maxTotalCharacters: maxTotalCharacters.value ?? WEB_LIMITS.crawlTotalCharactersDefault,
    },
  }
}
